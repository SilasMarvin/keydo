//! Helix-style in-buffer search and multi-cursor regex commands, as a
//! replaceable plugin.
//!
//! Navigation: `/` and `?` open a docked prompt above the status line; typing
//! previews the match incrementally by moving the editor's selection (matches
//! *are* selections here, so the highlight is free). `Enter` commits the
//! pattern to the buffer's last-search slot; `Esc` restores the original
//! selection and scroll. `n`/`N` jump between matches; in select mode they
//! accumulate matches as extra cursors.
//!
//! Multi-cursor regex (operate on the current selection(s)): `s` select one
//! cursor per match inside each selection, `S` split each selection on matches,
//! `K` keep only selections that match, `A-K` drop selections that match. These
//! reuse the same prompt and preview live from the original selection.
//!
//! The prompt is its own focusable widget. It reaches the editor with
//! [`WindowOps::with_focus`] — a deferred, write-only closure at the editor's
//! address — rather than dispatching actions: this is a private, same-window,
//! one-instance mutation, which is what reach is for. The matching runs in the
//! widget (it has read access to the shared buffer), so reach is used purely as
//! a selection setter and never needs to read anything back.

use keydo_core::action::KeydoAction;
use keydo_core::action::WidgetActionOutcome;
use keydo_core::action::WidgetActionResult;
use keydo_core::action::WidgetTarget;
use keydo_core::extensions::Extensible;
use keydo_core::input::TextInputConfig;
use keydo_core::input::TextInputMapper;
use keydo_core::keymap::LayerId;
use keydo_core::mode::register_mode;
use keydo_core::plugin::Plugin;
use keydo_core::plugin::PluginRegistrar;
use keydo_core::plugin::PluginResult;
use keydo_core::plugin::deps::ratatui::layout::Rect;
use keydo_core::plugin::deps::ratatui::text::Line;
use keydo_core::plugin::deps::ratatui::text::Span;
use keydo_core::register_widget_action_in;
use keydo_core::selection::Range;
use keydo_core::selection::Selection;
use keydo_core::selection::keep_or_remove_matches;
use keydo_core::selection::select_on_matches;
use keydo_core::selection::split_on_matches;
use keydo_core::term::TerminalInput;
use keydo_core::tui::widget::CurrentWidgetContext;
use keydo_core::tui::widget::DockPosition;
use keydo_core::tui::widget::Focusable;
use keydo_core::tui::widget::Renderable;
use keydo_core::tui::widget::ViewContext;
use keydo_core::tui::widget::WidgetId;
use keydo_core::tui::widget::cursor::Cursor;
use keydo_core::tui::widget::document::ViewPosition;
use keydo_core::tui::widget::editor::Editor;
use keydo_core::tui::widget::input_line::InputLine;
use keydo_core::window::FocusHandle;
use keydo_helix_movement::EditorNormal;
use keydo_helix_movement::EditorSelect;
use keydo_jump_list::Location;

mod engine;

use engine::Direction;
use engine::advancing_match;
use engine::build_regex;
use engine::count_and_index;
use engine::next_match;
use engine::prev_match;

/// Docked priority for the prompt. Higher than the status line (100) so it
/// stacks *above* it at the bottom of the window.
const SEARCH_DOCK_PRIORITY: u8 = 101;

/// Last committed search pattern, parked on the buffer (per-buffer scope).
/// `n`/`N` read it; the prompt writes it on `Enter` (search modes only — the
/// regex transforms do not touch the search register).
#[derive(Clone)]
struct LastSearch {
    pattern: String,
    direction: Direction,
}

/// What the prompt does with the pattern. Search modes navigate; the rest are
/// multi-cursor regex transforms over the original selection.
#[derive(Clone, Copy)]
enum PromptMode {
    /// `/` and `?`: jump the primary selection to a match.
    Search(Direction),
    /// `s`: one cursor per match inside each selection.
    Select,
    /// `S`: split each selection on matches (matches excluded).
    Split,
    /// `K` / `A-K`: keep (or drop) selections whose text matches.
    Keep { remove: bool },
}

impl PromptMode {
    fn prefix(self) -> &'static str {
        match self {
            PromptMode::Search(Direction::Forward) => "/ ",
            PromptMode::Search(Direction::Backward) => "? ",
            PromptMode::Select => "select:",
            PromptMode::Split => "split:",
            PromptMode::Keep { remove: false } => "keep:",
            PromptMode::Keep { remove: true } => "remove:",
        }
    }
}

// ---------------------------------------------------------------------------
// Prompt widget + mode
// ---------------------------------------------------------------------------

struct SearchMode;

register_mode! {
    SearchMode {
        const ID: &'static str = "keydo_buffer_search.search";
        const TITLE: &'static str = "Search";
        const DESCRIPTION: &'static str = "Incremental buffer search / regex prompt.";
        type Widget = SearchPrompt;
    }
}

enum PromptStatus {
    Empty,
    BadRegex,
    NoMatch,
    /// Search hit: 1-based index into the match set.
    Match {
        index: usize,
        total: usize,
    },
    /// Transform result: number of resulting selections.
    Selections(usize),
}

pub struct SearchPrompt {
    input: InputLine,
    editor: FocusHandle<Editor>,
    buffer_id: keydo_core::buffer::BufferId,
    origin_selection: Selection,
    origin_view: ViewPosition,
    mode: PromptMode,
    status: PromptStatus,
    /// The selection the editor previews, or `None` while it shows the origin.
    preview: Option<Selection>,
}

impl SearchPrompt {
    fn new(
        editor: FocusHandle<Editor>,
        buffer_id: keydo_core::buffer::BufferId,
        origin_selection: Selection,
        origin_view: ViewPosition,
        mode: PromptMode,
    ) -> Self {
        let input = InputLine::new().with_prefix(mode.prefix()).with_mapper(TextInputMapper::new(
            TextInputConfig { allow_tab: false, allow_enter: false, ..Default::default() },
        ));
        Self {
            input,
            editor,
            buffer_id,
            origin_selection,
            origin_view,
            mode,
            status: PromptStatus::Empty,
            preview: None,
        }
    }

    /// Recompute the result for the current pattern and preview it by setting
    /// the editor's selection. Called on every keystroke. The match/transform
    /// always runs against the *original* selection, so the preview is stable
    /// as the pattern grows.
    fn run(&mut self, ctx: &mut dyn keydo_core::context::ExecutionContext) {
        self.preview = None;
        let pattern = self.input.text();
        if pattern.is_empty() {
            self.status = PromptStatus::Empty;
            self.restore_origin(ctx);
            return;
        }
        let Some(re) = build_regex(&pattern) else {
            self.status = PromptStatus::BadRegex;
            self.restore_origin(ctx);
            return;
        };
        let Some(buffer) = ctx.buffers().get(self.buffer_id) else {
            return;
        };

        let (selection, status) = {
            let guard = buffer.read();
            let slice = guard.rope.slice(..);
            match self.mode {
                PromptMode::Search(direction) => {
                    let from = self.origin_selection.primary().cursor(slice);
                    let hit = match direction {
                        Direction::Forward => next_match(&re, slice, from),
                        Direction::Backward => prev_match(&re, slice, from),
                    };
                    match hit {
                        Some(range) => {
                            let (total, index) = count_and_index(&re, slice, range.start);
                            (
                                Some(Selection::single(range.start, range.end)),
                                PromptStatus::Match { index, total },
                            )
                        }
                        None => (None, PromptStatus::NoMatch),
                    }
                }
                PromptMode::Select => match select_on_matches(slice, &self.origin_selection, &re) {
                    Some(sel) => {
                        let n = sel.ranges().len();
                        (Some(sel), PromptStatus::Selections(n))
                    }
                    None => (None, PromptStatus::NoMatch),
                },
                PromptMode::Split => {
                    let sel = split_on_matches(slice, &self.origin_selection, &re);
                    let n = sel.ranges().len();
                    (Some(sel), PromptStatus::Selections(n))
                }
                PromptMode::Keep { remove } => {
                    match keep_or_remove_matches(slice, &self.origin_selection, &re, remove) {
                        Some(sel) => {
                            let n = sel.ranges().len();
                            (Some(sel), PromptStatus::Selections(n))
                        }
                        None => (None, PromptStatus::NoMatch),
                    }
                }
            }
        };

        self.status = status;
        match selection {
            Some(selection) => {
                self.preview = Some(selection.clone());
                if let Some(mut window) = ctx.current_window() {
                    window.with_focus(self.editor, move |e| e.set_selection(selection));
                }
            }
            None => self.restore_origin(ctx),
        }
    }

    fn restore_origin(&self, ctx: &mut dyn keydo_core::context::ExecutionContext) {
        let selection = self.origin_selection.clone();
        if let Some(mut window) = ctx.current_window() {
            window.with_focus(self.editor, move |e| e.set_selection(selection));
        }
    }

    fn status_text(&self) -> Option<String> {
        match self.status {
            PromptStatus::Empty => None,
            PromptStatus::BadRegex => Some("invalid pattern".to_string()),
            PromptStatus::NoMatch => Some("no matches".to_string()),
            PromptStatus::Match { index, total } => Some(format!("{index}/{total}")),
            PromptStatus::Selections(n) => Some(format!("{n} sels")),
        }
    }

    fn commit(
        &mut self,
        widget_id: WidgetId,
        _payload: &(),
        ctx: &mut dyn keydo_core::context::ExecutionContext,
    ) -> WidgetActionResult<Self> {
        // Only navigation writes the search register and jumps; transforms don't.
        if let PromptMode::Search(direction) = self.mode {
            let origin =
                Location { buffer: self.buffer_id, selection: self.origin_selection.clone() };
            if let Some(selection) = self.preview.take() {
                let to = Location { buffer: self.buffer_id, selection };
                if !to.same_place(&origin, ctx.buffers()) {
                    keydo_jump_list::push(ctx, origin);
                }
            }
            let pattern = self.input.text();
            if !pattern.is_empty()
                && let Some(buffer) = ctx.buffers().get(self.buffer_id)
            {
                buffer.write().extensions_mut().insert(LastSearch { pattern, direction });
            }
        }
        if let Some(mut window) = ctx.current_window() {
            window.remove_widget(widget_id);
        }
        Ok(WidgetActionOutcome::Done)
    }

    fn cancel(
        &mut self,
        widget_id: WidgetId,
        _payload: &(),
        ctx: &mut dyn keydo_core::context::ExecutionContext,
    ) -> WidgetActionResult<Self> {
        let selection = self.origin_selection.clone();
        let view = self.origin_view;
        if let Some(mut window) = ctx.current_window() {
            window.with_focus(self.editor, move |e| {
                e.set_selection(selection);
                e.document.state.view_position = view;
            });
            window.remove_widget(widget_id);
        }
        Ok(WidgetActionOutcome::Done)
    }
}

impl Renderable for SearchPrompt {
    fn render(
        &mut self,
        area: Rect,
        buf: &mut keydo_core::plugin::deps::ratatui::buffer::Buffer,
        ctx: &ViewContext,
        _current_widget_context: CurrentWidgetContext,
    ) {
        let theme = ctx.runtime().theme();
        let text_style = theme.get("ui.text");

        let status = self.status_text();
        let status_width = status.as_deref().map(|s| s.chars().count() as u16 + 1).unwrap_or(0);
        let input_area = Rect { width: area.width.saturating_sub(status_width), ..area };

        let text = self.input.text();
        let line = Line::from(Span::styled(text, text_style));
        self.input.render_with(input_area, buf, ctx, |_| line);

        if let Some(status) = status {
            let muted = theme.get("ui.text.muted");
            let x = area.right().saturating_sub(status_width);
            buf.set_string(x, area.y, &status, muted);
        }
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
}

impl Focusable for SearchPrompt {
    fn cursor(&self, area: Rect, ctx: &ViewContext) -> Option<Cursor> {
        self.input.cursor(area, ctx)
    }

    fn handle_input(
        &mut self,
        input: &TerminalInput,
        ctx: &mut dyn keydo_core::context::ExecutionContext,
    ) {
        if self.input.edit(input, ctx) {
            self.run(ctx);
        }
    }
}

// ---------------------------------------------------------------------------
// Editor-side actions: open the prompt, jump between matches
// ---------------------------------------------------------------------------

fn open(
    editor: &mut Editor,
    ctx: &mut dyn keydo_core::context::ExecutionContext,
    mode: PromptMode,
) -> WidgetActionResult<Editor> {
    let Some(active) =
        ctx.current_window().and_then(|window| window.focused_widget().typed::<Editor>())
    else {
        return Ok(WidgetActionOutcome::Done);
    };
    let editor_handle = active.handle;
    let origin_selection = editor.document.selection().clone();
    // The view a cancel goes back to is the one the user was about to be shown.
    editor.document.scroll_to_cursor(&ctx.config().editor);
    let origin_view = editor.document.state.view_position;
    let buffer_id = editor.document.buffer.read().id;

    let widget = SearchPrompt::new(editor_handle, buffer_id, origin_selection, origin_view, mode);
    let Some(mut window) = ctx.current_window() else { return Ok(WidgetActionOutcome::Done) };
    let handle = window.add_docked_focus::<SearchMode>(
        widget,
        DockPosition::Bottom,
        1,
        SEARCH_DOCK_PRIORITY,
    );
    window.set_focus(handle)?;
    Ok(WidgetActionOutcome::Done)
}

/// Move (or extend) to the next/previous match of the buffer's last search.
/// `key_forward` is whether the pressed key means "next" (`n`); the actual
/// search direction folds in the original `/` vs `?` direction so `n` always
/// repeats the original direction and `N` reverses it.
fn search_move(editor: &mut Editor, key_forward: bool, extend: bool) {
    let buffer = editor.document.buffer.clone();
    let guard = buffer.read();
    let Some(last) = guard.extensions().get::<LastSearch>().cloned() else {
        return;
    };
    let Some(re) = build_regex(&last.pattern) else {
        return;
    };
    let slice = guard.rope.slice(..);
    let search_dir = if key_forward { last.direction } else { last.direction.reverse() };
    let primary = editor.document.selection().primary();
    let from = match search_dir {
        Direction::Forward => primary.to(),
        Direction::Backward => primary.from(),
    };
    let hit = advancing_match(&re, slice, from, search_dir);
    drop(guard);

    let Some(range) = hit else {
        return;
    };
    editor.set_selection(if extend {
        editor.document.selection().clone().push(Range::new(range.start, range.end))
    } else {
        Selection::single(range.start, range.end)
    });
}

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Wrap an escaped fragment in `\b` on whichever ends abut a word character
fn word_bounded(escaped: &str, raw: &str) -> String {
    let mut out = String::new();
    if raw.chars().next().is_some_and(is_word_char) {
        out.push_str("\\b");
    }
    out.push_str(escaped);
    if raw.chars().last().is_some_and(is_word_char) {
        out.push_str("\\b");
    }
    out
}

/// `*` / `A-*`: set the buffer's last-search to the current selection(s),
/// regex-escaped and joined with `|`. With `word_boundary`, each fragment is
/// `\b`-wrapped where it abuts a word character. Does not move — like Helix, it only
/// sets the register, so `n`/`N` then navigate.
///
/// Empty ranges are skipped, and if that leaves nothing this is a no-op.
fn search_selection(editor: &mut Editor, word_boundary: bool) {
    let buffer = editor.document.buffer.clone();
    let pattern = {
        let guard = buffer.read();
        let slice = guard.rope.slice(..);
        let mut pieces = Vec::new();
        for range in editor.document.selection().iter() {
            if range.is_empty() {
                continue;
            }
            let text = range.fragment(slice);
            let escaped = regex::escape(&text);
            pieces.push(if word_boundary { word_bounded(&escaped, &text) } else { escaped });
        }
        if pieces.is_empty() {
            return;
        }
        pieces.join("|")
    };
    buffer.write().extensions_mut().insert(LastSearch { pattern, direction: Direction::Forward });
}

/// Define an editor-targeted search action (registered for all editor modes)
/// backed by an already-defined handler fn with the full widget-action
/// signature.
macro_rules! editor_search_action {
    ($action:ident, $id:literal, $title:literal, $desc:literal, $handler:path) => {
        pub struct $action;

        impl KeydoAction for $action {
            const ID: &'static str = $id;
            const TITLE: &'static str = $title;
            const DESCRIPTION: &'static str = $desc;
            const CATEGORY: &'static str = "Search";
            type Params = ();
            type Target = WidgetTarget<Editor>;
        }

        register_widget_action_in!($action, *, $handler);
    };
}

/// Define an editor-action handler. The body operates on the bound `editor`
/// (and `ctx`, available but usually unused) and the handler returns `Done`.
macro_rules! editor_handler {
    (fn $name:ident($ed:ident, $ctx:ident) $body:block) => {
        fn $name(
            $ed: &mut Editor,
            _id: WidgetId,
            _payload: &(),
            $ctx: &mut dyn keydo_core::context::ExecutionContext,
        ) -> WidgetActionResult<Editor> {
            $body
        }
    };
}

editor_handler!(fn open_forward(editor, ctx) { open(editor, ctx, PromptMode::Search(Direction::Forward)) });
editor_handler!(fn open_backward(editor, ctx) { open(editor, ctx, PromptMode::Search(Direction::Backward)) });
editor_handler!(fn select_regex(editor, ctx) { open(editor, ctx, PromptMode::Select) });
editor_handler!(fn split_selection(editor, ctx) { open(editor, ctx, PromptMode::Split) });
editor_handler!(fn keep_selections(editor, ctx) { open(editor, ctx, PromptMode::Keep { remove: false }) });
editor_handler!(fn remove_selections(editor, ctx) { open(editor, ctx, PromptMode::Keep { remove: true }) });

editor_handler!(fn search_selection_bounded(editor, _ctx) { search_selection(editor, true); Ok(WidgetActionOutcome::Done) });
editor_handler!(fn search_selection_plain(editor, _ctx) { search_selection(editor, false); Ok(WidgetActionOutcome::Done) });
editor_handler!(fn search_next(editor, _ctx) { search_move(editor, true, false); Ok(WidgetActionOutcome::Done) });
editor_handler!(fn search_prev(editor, _ctx) { search_move(editor, false, false); Ok(WidgetActionOutcome::Done) });
editor_handler!(fn extend_search_next(editor, _ctx) { search_move(editor, true, true); Ok(WidgetActionOutcome::Done) });
editor_handler!(fn extend_search_prev(editor, _ctx) { search_move(editor, false, true); Ok(WidgetActionOutcome::Done) });

editor_search_action!(
    OpenSearch,
    "keydo_buffer_search.open",
    "Search",
    "Open the incremental search prompt (forward).",
    open_forward
);
editor_search_action!(
    OpenSearchBackward,
    "keydo_buffer_search.open_backward",
    "Search Backward",
    "Open the incremental search prompt (backward).",
    open_backward
);
editor_search_action!(
    SearchNext,
    "keydo_buffer_search.next",
    "Next Match",
    "Move the primary selection to the next match.",
    search_next
);
editor_search_action!(
    SearchPrev,
    "keydo_buffer_search.prev",
    "Previous Match",
    "Move the primary selection to the previous match.",
    search_prev
);
editor_search_action!(
    ExtendSearchNext,
    "keydo_buffer_search.extend_next",
    "Extend to Next Match",
    "Add the next match to the selection as a new cursor.",
    extend_search_next
);
editor_search_action!(
    ExtendSearchPrev,
    "keydo_buffer_search.extend_prev",
    "Extend to Previous Match",
    "Add the previous match to the selection as a new cursor.",
    extend_search_prev
);
editor_search_action!(
    SelectRegex,
    "keydo_buffer_search.select_regex",
    "Select All Regex Matches",
    "Select one cursor per regex match inside the current selection(s).",
    select_regex
);
editor_search_action!(
    SplitSelection,
    "keydo_buffer_search.split_selection",
    "Split Selection on Regex",
    "Split each selection at regex matches (the matches are excluded).",
    split_selection
);
editor_search_action!(
    KeepSelections,
    "keydo_buffer_search.keep_selections",
    "Keep Matching Selections",
    "Keep only selections whose text matches the regex.",
    keep_selections
);
editor_search_action!(
    RemoveSelections,
    "keydo_buffer_search.remove_selections",
    "Remove Matching Selections",
    "Drop selections whose text matches the regex.",
    remove_selections
);
editor_search_action!(
    SearchSelection,
    "keydo_buffer_search.search_selection",
    "Search Current Selection",
    "Set the search to the current selection, wrapped at word boundaries.",
    search_selection_bounded
);
editor_search_action!(
    SearchSelectionPlain,
    "keydo_buffer_search.search_selection_plain",
    "Search Current Selection (Literal)",
    "Set the search to the current selection, without word boundaries.",
    search_selection_plain
);

// ---------------------------------------------------------------------------
// Prompt-side actions: commit / cancel
// ---------------------------------------------------------------------------

struct CommitSearch;
impl KeydoAction for CommitSearch {
    const ID: &'static str = "keydo_buffer_search.commit";
    const TITLE: &'static str = "Commit Search";
    const DESCRIPTION: &'static str = "Confirm the search and close the prompt.";
    const CATEGORY: &'static str = "Search";
    const SEARCHABLE: bool = false;
    type Params = ();
    type Target = WidgetTarget<SearchPrompt>;
}
register_widget_action_in!(CommitSearch, SearchMode, SearchPrompt::commit);

struct CancelSearch;
impl KeydoAction for CancelSearch {
    const ID: &'static str = "keydo_buffer_search.cancel";
    const TITLE: &'static str = "Cancel Search";
    const DESCRIPTION: &'static str = "Abort the search, restoring the original selection.";
    const CATEGORY: &'static str = "Search";
    const SEARCHABLE: bool = false;
    type Params = ();
    type Target = WidgetTarget<SearchPrompt>;
}
register_widget_action_in!(CancelSearch, SearchMode, SearchPrompt::cancel);

// ---------------------------------------------------------------------------
// Plugin
// ---------------------------------------------------------------------------

pub struct BufferSearchPlugin;

impl Plugin for BufferSearchPlugin {
    fn setup(&mut self, registrar: &mut PluginRegistrar<'_, Self>) -> PluginResult {
        let layer =
            registrar.keymaps_mut().push_layer(LayerId::new("keydo_buffer_search.defaults"), 0);

        // Navigation.
        layer.bind::<EditorNormal>().action::<OpenSearch>().keys("/");
        layer.bind::<EditorNormal>().action::<OpenSearchBackward>().keys("?");
        layer.bind::<EditorNormal>().action::<SearchNext>().keys("n");
        layer.bind::<EditorNormal>().action::<SearchPrev>().keys("N");

        layer.bind::<EditorSelect>().action::<OpenSearch>().keys("/");
        layer.bind::<EditorSelect>().action::<OpenSearchBackward>().keys("?");
        layer.bind::<EditorSelect>().action::<ExtendSearchNext>().keys("n");
        layer.bind::<EditorSelect>().action::<ExtendSearchPrev>().keys("N");

        // Multi-cursor regex transforms (normal and select mode).
        layer.bind::<EditorNormal>().action::<SelectRegex>().keys("s");
        layer.bind::<EditorNormal>().action::<SplitSelection>().keys("S");
        layer.bind::<EditorNormal>().action::<KeepSelections>().keys("K");
        layer.bind::<EditorNormal>().action::<RemoveSelections>().keys("Alt+K");

        layer.bind::<EditorSelect>().action::<SelectRegex>().keys("s");
        layer.bind::<EditorSelect>().action::<SplitSelection>().keys("S");
        layer.bind::<EditorSelect>().action::<KeepSelections>().keys("K");
        layer.bind::<EditorSelect>().action::<RemoveSelections>().keys("Alt+K");

        // Search the current selection.
        layer.bind::<EditorNormal>().action::<SearchSelection>().keys("*");
        layer.bind::<EditorNormal>().action::<SearchSelectionPlain>().keys("Alt+*");
        layer.bind::<EditorSelect>().action::<SearchSelection>().keys("*");
        layer.bind::<EditorSelect>().action::<SearchSelectionPlain>().keys("Alt+*");

        // Prompt.
        layer.bind::<SearchMode>().action::<CommitSearch>().keys("Enter");
        layer.bind::<SearchMode>().action::<CancelSearch>().keys("Esc");

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use keydo_core::buffer::core::Buffer;
    use keydo_core::buffer::core::BufferSource;
    use keydo_core::config::EditorConfig;
    use keydo_core::movement::Movement;
    use keydo_core::test::runtime;
    use keydo_core::test::runtime::NoopDispatchSink;
    use keydo_core::test::runtime::Stage;
    use keydo_core::tui::widget::document::ViewAlign;
    use keydo_jump_list::list::JumpList;
    use ropey::Rope;

    use super::*;

    /// Runs `mode`'s prompt over "one two one" with `pattern` and presses Enter, returning how many
    /// jumps that made.
    fn jumps_after(mode: PromptMode, pattern: &str) -> usize {
        let buffer = Buffer::from_rope_with_source(
            BufferSource::Memory { name: "searched".into() },
            Rope::from_str("one two one\n"),
            None,
        );
        let mut stage =
            Stage::new(runtime::env(EditorConfig::default()), buffer, Arc::new(NoopDispatchSink));
        stage.act(|editor: &mut Editor, _, ctx| open(editor, ctx, mode).expect("the prompt opens"));
        stage.act(|prompt: &mut SearchPrompt, widget_id, ctx| {
            prompt.input.set_text(pattern);
            prompt.run(ctx);
            prompt.commit(widget_id, &(), ctx).expect("the search commits")
        });
        let extensions = stage.window().read_extensions().expect("unlocked");
        extensions.get::<JumpList>().map_or(0, JumpList::len)
    }

    const SEARCH: PromptMode = PromptMode::Search(Direction::Forward);

    #[test]
    fn cancelling_restores_the_view_an_alignment_asked_for_just_before_the_search_would_draw() {
        let text: String = (0..200).map(|i| format!("line {i}\n")).collect();
        let buffer = Buffer::from_rope_with_source(
            BufferSource::Memory { name: "searched".into() },
            Rope::from_str(&text),
            None,
        );
        let mut stage =
            Stage::new(runtime::env(EditorConfig::default()), buffer, Arc::new(NoopDispatchSink));
        stage.draw();
        stage.act(|editor: &mut Editor, _, _| editor.goto_line(101, Movement::Move));
        stage.draw();

        // No frame between asking for the alignment and opening the prompt.
        stage.act(|editor: &mut Editor, _, ctx| {
            editor.align_view(ViewAlign::Top);
            open(editor, ctx, SEARCH).expect("the prompt opens")
        });
        stage.draw();
        stage.act(|prompt: &mut SearchPrompt, widget_id, ctx| {
            prompt.cancel(widget_id, &(), ctx).expect("the search cancels")
        });

        // The cursor's line a scrolloff of 3 from the top.
        assert_eq!(stage.draw()[..4], ["line 97", "line 98", "line 99", "line 100"]);
    }

    #[test]
    fn a_search_that_matches_records_a_jump() {
        assert_eq!(jumps_after(SEARCH, "two"), 1);
    }

    #[test]
    fn a_search_that_goes_nowhere_records_nothing() {
        assert_eq!(jumps_after(SEARCH, ""), 0);
        assert_eq!(jumps_after(SEARCH, "("), 0);
        assert_eq!(jumps_after(SEARCH, "three"), 0);
    }

    #[test]
    fn reshaping_the_selection_records_nothing() {
        assert_eq!(jumps_after(PromptMode::Select, "o"), 0);
        assert_eq!(jumps_after(PromptMode::Split, "o"), 0);
        assert_eq!(jumps_after(PromptMode::Keep { remove: false }, "o"), 0);
        assert_eq!(jumps_after(PromptMode::Keep { remove: true }, "x"), 0);
    }

    #[test]
    fn word_bounded_wraps_only_word_adjacent_ends() {
        // A bare word gets `\b` on both ends.
        assert_eq!(word_bounded(&regex::escape("foo"), "foo"), r"\bfoo\b");
        // Punctuation ends are not word boundaries.
        assert_eq!(word_bounded(&regex::escape("(x"), "(x"), r"\(x\b");
        assert_eq!(word_bounded(&regex::escape("x)"), "x)"), r"\bx\)");
        // Regex metacharacters in the selection are escaped, not interpreted.
        assert_eq!(word_bounded(&regex::escape("a.b"), "a.b"), r"\ba\.b\b");
    }
}
