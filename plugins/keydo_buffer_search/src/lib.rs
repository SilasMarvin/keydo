//! In-buffer search and Helix-style multi-cursor regex commands, as a
//! replaceable plugin. The keys named here are the ones Helix movement binds.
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
//! [`CtxMut::reach`] — a deferred, write-only closure at the editor's
//! address — rather than dispatching actions: this is a private, same-window,
//! one-instance mutation, which is what reach is for. The matching runs in the
//! widget (it has read access to the shared buffer), so reach is used purely as
//! a selection setter and never needs to read anything back.

use std::ops;

use keydo_core::action::Action;
use keydo_core::action::WidgetActionOutcome;
use keydo_core::action::WidgetTarget;
use keydo_core::action::invocation::ActionInvocation;
use keydo_core::context::Ctx;
use keydo_core::context::CtxMut;
use keydo_core::context::Of;
use keydo_core::input::TextInputConfig;
use keydo_core::input::TextInputMapper;
use keydo_core::keymap::KeymapLayer;
use keydo_core::mode::Mode;
use keydo_core::movement::Direction;
use keydo_core::plugin::Plugin;
use keydo_core::plugin::deps::ratatui::buffer::Buffer;
use keydo_core::plugin::deps::ratatui::layout::Rect;
use keydo_core::plugin::deps::ratatui::text::Line;
use keydo_core::plugin::registrar::PluginRegistrar;
use keydo_core::register_action;
use keydo_core::register_mode;
use keydo_core::selection::Range;
use keydo_core::selection::Selection;
use keydo_core::selection::keep_or_remove_matches;
use keydo_core::selection::select_on_matches;
use keydo_core::selection::split_on_matches;
use keydo_core::term::TerminalInput;
use keydo_core::theme::ui;
use keydo_core::tui::widget::DockPosition;
use keydo_core::tui::widget::Focus;
use keydo_core::tui::widget::Focusable;
use keydo_core::tui::widget::Renderable;
use keydo_core::tui::widget::cursor::Cursor;
use keydo_core::tui::widget::document::ViewPosition;
use keydo_core::tui::widget::editor::Editor;
use keydo_core::tui::widget::input_line::InputLine;
use keydo_core::window::handle::Handle;
use keydo_jump_list::Location;

mod engine;
mod last_search;

use engine::advancing_match;
use engine::build_regex;
use engine::count_and_index;
use engine::next_match;
use engine::prev_match;
pub use last_search::LastSearch;

/// Docked priority for the prompt. Higher than the status line (100) so it
/// stacks *above* it at the bottom of the window.
const SEARCH_DOCK_PRIORITY: u8 = 101;

/// A search that is part of another plugin's command, such as the motion of an operator.
///
/// The prompt shows matches as they are typed and on `Enter` makes the search the buffer's
/// [`LastSearch`]. It then puts the editor's selection back and leaves the rest to `then`.
#[derive(Debug, Clone)]
pub struct SearchCommand {
    pub direction: Direction,
    /// Which match to show, counting from the cursor.
    pub count: usize,
    /// The selection to show for a match, given the one the editor had.
    pub preview: fn(&Selection, ops::Range<usize>) -> Selection,
    /// Runs in the window after `Enter`.
    pub then: ActionInvocation,
    /// Runs in the window after `Esc`, or after `Enter` when nothing matches, or at once when the
    /// prompt cannot open.
    pub cancelled: ActionInvocation,
}

/// What the prompt does with the pattern. Search modes navigate; the rest are
/// multi-cursor regex transforms over the original selection.
#[derive(Clone)]
enum PromptMode {
    /// `/` and `?`: jump the primary selection to a match.
    Search(Direction),
    /// A search for another plugin's command, which moves the cursor itself.
    Command(SearchCommand),
    /// `s`: one cursor per match inside each selection.
    Select,
    /// `S`: split each selection on matches (matches excluded).
    Split,
    /// `K` / `A-K`: keep (or drop) selections whose text matches.
    Keep { remove: bool },
}

impl PromptMode {
    fn prefix(&self) -> &'static str {
        match self {
            PromptMode::Search(direction)
            | PromptMode::Command(SearchCommand { direction, .. }) => match direction {
                Direction::Forward => "/ ",
                Direction::Backward => "? ",
            },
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

impl Mode for SearchMode {
    const ID: &'static str = "keydo_buffer_search.search";
    const TITLE: &'static str = "Search";
    const DESCRIPTION: &'static str = "Incremental buffer search / regex prompt.";
    type Widget = SearchPrompt;
}

register_mode!(SearchMode);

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
    editor: Handle<Editor>,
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
        editor: Handle<Editor>,
        buffer_id: keydo_core::buffer::BufferId,
        origin_selection: Selection,
        origin_view: ViewPosition,
        mode: PromptMode,
    ) -> Self {
        let input = InputLine::new()
            .with_prefix(mode.prefix())
            .with_mapper(TextInputMapper::new(TextInputConfig::single_line()));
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
    fn run(&mut self, ctx: &mut CtxMut<'_, Of<Self>>) {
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
            let slice = guard.rope().slice(..);
            let from = self.origin_selection.primary().cursor(slice);
            let matched = |hit: Option<ops::Range<usize>>, show: &dyn Fn(_) -> Selection| {
                let Some(range) = hit else { return (None, PromptStatus::NoMatch) };
                let (total, index) = count_and_index(&re, slice, range.start);
                (Some(show(range)), PromptStatus::Match { index, total })
            };
            match &self.mode {
                PromptMode::Search(direction) => {
                    let hit = match direction {
                        Direction::Forward => next_match(&re, slice, from),
                        Direction::Backward => prev_match(&re, slice, from),
                    };
                    matched(hit, &|range| Selection::single(range.start, range.end))
                }
                PromptMode::Command(command) => {
                    let search = LastSearch { regex: re.clone(), direction: command.direction };
                    let hit = search.nth(slice, from, command.direction, command.count);
                    matched(hit, &|range| (command.preview)(&self.origin_selection, range))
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
                    match keep_or_remove_matches(slice, &self.origin_selection, &re, *remove) {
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
                ctx.reach(self.editor, move |e| e.set_selection(selection));
            }
            None => self.restore_origin(ctx),
        }
    }

    fn restore_origin(&self, ctx: &mut CtxMut<'_, Of<Self>>) {
        let selection = self.origin_selection.clone();
        ctx.reach(self.editor, move |e| e.set_selection(selection));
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

    fn layout(&self, area: Rect) -> (Rect, Option<String>) {
        let status = self.status_text();
        let width = status.as_deref().map_or(0, |s| s.len() as u16 + 1);
        (Rect { width: area.width.saturating_sub(width), ..area }, status)
    }

    fn commit(
        &mut self,
        _payload: &(),
        ctx: &mut CtxMut<'_, Of<Self>>,
    ) -> anyhow::Result<WidgetActionOutcome<Self>> {
        if let PromptMode::Command(command) = self.mode.clone() {
            self.commit_for(command, ctx);
            return Ok(WidgetActionOutcome::done());
        }
        // Only navigation writes the search register and jumps; transforms don't.
        if let PromptMode::Search(direction) = self.mode {
            let origin =
                Location { buffer: self.buffer_id, selection: self.origin_selection.clone() };
            if let Some(selection) = self.preview.take() {
                let to = Location { buffer: self.buffer_id, selection };
                if !to.same_place(&origin, ctx.buffers()) {
                    keydo_jump_list::push(&mut ctx.in_window_mut(), origin);
                }
            }
            if let Some(search) = LastSearch::new(&self.input.text(), direction)
                && let Some(buffer) = ctx.buffers().get(self.buffer_id)
            {
                search.remember(&mut buffer.write());
            }
        }
        ctx.remove();
        Ok(WidgetActionOutcome::done())
    }

    /// Leaves the search to `command`, or drops it when nothing matches. An empty pattern repeats
    /// the last one.
    fn commit_for(&self, command: SearchCommand, ctx: &mut CtxMut<'_, Of<Self>>) {
        let pattern = self.input.text();
        let mut found = false;
        if let Some(buffer) = ctx.buffers().get(self.buffer_id) {
            let mut buffer = buffer.write();
            let search = if pattern.is_empty() {
                let last = LastSearch::of(&buffer).cloned();
                last.map(|last| LastSearch { direction: command.direction, ..last })
            } else {
                LastSearch::new(&pattern, command.direction)
            };
            if let Some(search) = search {
                found = pattern.is_empty() || self.preview.is_some();
                search.remember(&mut buffer);
            }
        }
        self.restore_origin(ctx);
        ctx.remove();
        let next = if found { command.then } else { command.cancelled };
        ctx.dispatch().dispatch_invocation_in(ctx.window_id(), next);
    }

    fn cancel(
        &mut self,
        _payload: &(),
        ctx: &mut CtxMut<'_, Of<Self>>,
    ) -> anyhow::Result<WidgetActionOutcome<Self>> {
        if let PromptMode::Command(command) = self.mode.clone() {
            ctx.dispatch().dispatch_invocation_in(ctx.window_id(), command.cancelled);
        }
        let selection = self.origin_selection.clone();
        let view = self.origin_view;
        ctx.reach(self.editor, move |e| {
            e.set_selection(selection);
            e.document_mut().set_view(view);
        });
        ctx.remove();
        Ok(WidgetActionOutcome::done())
    }
}

impl Renderable for SearchPrompt {
    type Mount = Focus;

    fn render(&self, area: Rect, buf: &mut Buffer, ctx: Ctx<'_, Of<Self>>) {
        let theme = ctx.runtime().theme();
        let text_style = theme.get(ui::TEXT);

        let (input_area, status) = self.layout(area);
        self.input.render_with(input_area, buf, |line| Line::styled(line.text, text_style));

        if let Some(status) = status {
            let muted = theme.get(ui::TEXT_MUTED);
            buf.set_string(input_area.right(), area.y, &status, muted);
        }
    }
}

impl Focusable for SearchPrompt {
    fn cursor(&self, area: Rect, _ctx: Ctx<'_, Of<Self>>) -> Option<Cursor> {
        self.input.cursor(self.layout(area).0)
    }

    fn handle_input(&mut self, input: &TerminalInput, ctx: &mut CtxMut<'_, Of<Self>>) {
        if self.input.edit(input, &ctx.config().editor) {
            self.run(ctx);
        }
    }
}

// ---------------------------------------------------------------------------
// Editor-side actions: open the prompt, jump between matches
// ---------------------------------------------------------------------------

/// Opens the search prompt for `command`.
pub fn open_for(editor: &Editor, ctx: &mut CtxMut<'_, Of<Editor>>, command: SearchCommand) {
    let cancelled = command.cancelled.clone();
    if !open_prompt(editor, ctx, PromptMode::Command(command)) {
        ctx.dispatch().dispatch_invocation_in(ctx.window_id(), cancelled);
    }
}

fn open(
    editor: &mut Editor,
    ctx: &mut CtxMut<'_, Of<Editor>>,
    mode: PromptMode,
) -> anyhow::Result<WidgetActionOutcome<Editor>> {
    open_prompt(editor, ctx, mode);
    Ok(WidgetActionOutcome::done())
}

/// Gives whether the prompt opened, which it cannot over an editor that is not laid out.
fn open_prompt(editor: &Editor, ctx: &mut CtxMut<'_, Of<Editor>>, mode: PromptMode) -> bool {
    let Some(area) = ctx.area() else { return false };
    let origin_selection = editor.document().selection().clone();
    let origin_view = editor.document().laid(area, Some(ctx.mode()), ctx.in_window()).view();
    let buffer_id = editor.document().buffer().read().id();

    let widget = SearchPrompt::new(ctx.handle(), buffer_id, origin_selection, origin_view, mode);
    let handle =
        ctx.add_docked_focus::<SearchMode>(widget, DockPosition::Bottom, 1, SEARCH_DOCK_PRIORITY);
    ctx.set_focus(handle);
    true
}

/// Move (or extend) to the next/previous match of the buffer's last search.
/// `key_forward` is whether the pressed key means "next" (`n`); the actual
/// search direction folds in the original `/` vs `?` direction so `n` always
/// repeats the original direction and `N` reverses it.
fn search_move(editor: &mut Editor, key_forward: bool, extend: bool) {
    let buffer = editor.document().buffer().clone();
    let guard = buffer.read();
    let Some(last) = LastSearch::of(&guard).cloned() else {
        return;
    };
    let slice = guard.rope().slice(..);
    let search_dir = if key_forward { last.direction } else { engine::reversed(last.direction) };
    let primary = editor.document().selection().primary();
    let from = match search_dir {
        Direction::Forward => primary.to(),
        Direction::Backward => primary.from(),
    };
    let hit = advancing_match(&last.regex, slice, from, search_dir);
    drop(guard);

    let Some(range) = hit else {
        return;
    };
    editor.set_selection(if extend {
        editor.document().selection().clone().push(Range::new(range.start, range.end))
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
    let buffer = editor.document().buffer().clone();
    let pattern = {
        let guard = buffer.read();
        let slice = guard.rope().slice(..);
        let mut pieces = Vec::new();
        for range in editor.document().selection().iter() {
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
    if let Some(search) = LastSearch::new(&pattern, Direction::Forward) {
        search.remember(&mut buffer.write());
    }
}

/// Define an editor-targeted search action (registered for all editor modes)
/// backed by an already-defined handler fn with the full widget-action
/// signature.
macro_rules! editor_search_action {
    ($action:ident, $id:literal, $title:literal, $desc:literal, $handler:path) => {
        pub struct $action;

        impl Action for $action {
            const ID: &'static str = $id;
            const TITLE: &'static str = $title;
            const DESCRIPTION: &'static str = $desc;
            const CATEGORY: &'static str = "Search";
            type Params = ();
            type Target = WidgetTarget<Editor>;
        }

        register_action!($action, in *, $handler);
    };
}

/// Define an editor-action handler. The body operates on the bound `editor`
/// (and `ctx`, available but usually unused) and the handler returns `Done`.
macro_rules! editor_handler {
    (fn $name:ident($ed:ident, $ctx:ident) $body:block) => {
        fn $name(
            $ed: &mut Editor,
            _payload: &(),
            $ctx: &mut CtxMut<'_, Of<Editor>>,
        ) -> anyhow::Result<WidgetActionOutcome<Editor>> {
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

editor_handler!(fn search_selection_bounded(editor, _ctx) { search_selection(editor, true); Ok(WidgetActionOutcome::done()) });
editor_handler!(fn search_selection_plain(editor, _ctx) { search_selection(editor, false); Ok(WidgetActionOutcome::done()) });
editor_handler!(fn search_next(editor, _ctx) { search_move(editor, true, false); Ok(WidgetActionOutcome::done()) });
editor_handler!(fn search_prev(editor, _ctx) { search_move(editor, false, false); Ok(WidgetActionOutcome::done()) });
editor_handler!(fn extend_search_next(editor, _ctx) { search_move(editor, true, true); Ok(WidgetActionOutcome::done()) });
editor_handler!(fn extend_search_prev(editor, _ctx) { search_move(editor, false, true); Ok(WidgetActionOutcome::done()) });

editor_search_action!(
    OpenSearch,
    "keydo_buffer_search.open_search",
    "Open Search",
    "Search forward for a regex, showing matches as it is typed.",
    open_forward
);
editor_search_action!(
    OpenSearchBackward,
    "keydo_buffer_search.open_search_backward",
    "Open Search Backward",
    "Search backward for a regex, showing matches as it is typed.",
    open_backward
);
editor_search_action!(
    GotoNextMatch,
    "keydo_buffer_search.goto_next_match",
    "Go to Next Match",
    "Move the primary selection to the next match.",
    search_next
);
editor_search_action!(
    GotoPrevMatch,
    "keydo_buffer_search.goto_prev_match",
    "Go to Previous Match",
    "Move the primary selection to the previous match.",
    search_prev
);
editor_search_action!(
    AddCursorAtNextMatch,
    "keydo_buffer_search.add_cursor_at_next_match",
    "Add Cursor at Next Match",
    "Add the next match to the selection as a new cursor.",
    extend_search_next
);
editor_search_action!(
    AddCursorAtPrevMatch,
    "keydo_buffer_search.add_cursor_at_prev_match",
    "Add Cursor at Previous Match",
    "Add the previous match to the selection as a new cursor.",
    extend_search_prev
);
editor_search_action!(
    SelectRegexMatchesInSelection,
    "keydo_buffer_search.select_regex_matches_in_selection",
    "Select Regex Matches in Selection",
    "Select every match of a regex inside the selections.",
    select_regex
);
editor_search_action!(
    SplitSelectionOnRegex,
    "keydo_buffer_search.split_selection_on_regex",
    "Split Selection on Regex",
    "Split each selection at the matches of a regex, leaving the matches out.",
    split_selection
);
editor_search_action!(
    KeepMatchingSelections,
    "keydo_buffer_search.keep_matching_selections",
    "Keep Matching Selections",
    "Keep only the selections whose text matches a regex.",
    keep_selections
);
editor_search_action!(
    RemoveMatchingSelections,
    "keydo_buffer_search.remove_matching_selections",
    "Remove Matching Selections",
    "Remove the selections whose text matches a regex.",
    remove_selections
);
editor_search_action!(
    UseSelectionForSearch,
    "keydo_buffer_search.use_selection_for_search",
    "Use Selection for Search",
    "Make the selected text the search pattern, matching it only as whole words.",
    search_selection_bounded
);
editor_search_action!(
    UseSelectionForSearchWithoutWordBoundaries,
    "keydo_buffer_search.use_selection_for_search_without_word_boundaries",
    "Use Selection for Search Without Word Boundaries",
    "Make the selected text the search pattern, matching it inside words too.",
    search_selection_plain
);

// ---------------------------------------------------------------------------
// Prompt-side actions: commit / cancel
// ---------------------------------------------------------------------------

struct ConfirmSearch;
impl Action for ConfirmSearch {
    const ID: &'static str = "keydo_buffer_search.confirm_search";
    const TITLE: &'static str = "Confirm Search";
    const DESCRIPTION: &'static str = "Close the search prompt and keep what it found.";
    const CATEGORY: &'static str = "Search";
    const SEARCHABLE: bool = false;
    type Params = ();
    type Target = WidgetTarget<SearchPrompt>;
}
register_action!(ConfirmSearch, in SearchMode, SearchPrompt::commit);

struct CancelSearch;
impl Action for CancelSearch {
    const ID: &'static str = "keydo_buffer_search.cancel_search";
    const TITLE: &'static str = "Cancel Search";
    const DESCRIPTION: &'static str = "Close the search prompt and restore the selection.";
    const CATEGORY: &'static str = "Search";
    const SEARCHABLE: bool = false;
    type Params = ();
    type Target = WidgetTarget<SearchPrompt>;
}
register_action!(CancelSearch, in SearchMode, SearchPrompt::cancel);

// ---------------------------------------------------------------------------
// Plugin
// ---------------------------------------------------------------------------

/// Binds the default keys, which are the prompt's own, in `layer`. [`BufferSearchPlugin`] calls it.
pub fn install_default_keymap(layer: &mut KeymapLayer) {
    layer.bind::<SearchMode>().action::<ConfirmSearch>().keys("Enter");
    layer.bind::<SearchMode>().action::<CancelSearch>().keys("Esc");
}

/// The search prompt. The keys that open it and go to matches are the movement plugin's to bind.
pub struct BufferSearchPlugin;

impl Plugin for BufferSearchPlugin {
    type Requires = ();

    fn setup(&mut self, registrar: &mut PluginRegistrar<'_, Self>) -> anyhow::Result<()> {
        install_default_keymap(registrar.default_keys());
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use keydo_core::action::ActionId;
    use keydo_core::buffer::core::Buffer;
    use keydo_core::buffer::core::BufferSource;
    use keydo_core::config::EditorConfig;
    use keydo_core::test::runtime;
    use keydo_core::test::runtime::NoopDispatchSink;
    use keydo_core::test::runtime::Recorder;
    use keydo_core::test::runtime::Stage;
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
        stage.act(|editor: &mut Editor, ctx| open(editor, ctx, mode).expect("the prompt opens"));
        stage.act(|prompt: &mut SearchPrompt, ctx| {
            prompt.input.set_text(pattern);
            prompt.run(ctx);
            prompt.commit(&(), ctx).expect("the search commits")
        });
        let extensions = stage.window().read_extensions().expect("unlocked");
        extensions.get::<JumpList>().map_or(0, JumpList::len)
    }

    /// Searches "one two one" for `pattern` as part of a command that `then` finishes and
    /// `cancelled` drops, ending with `Enter` or else `Esc`. Gives which of them ran.
    fn command_after(pattern: &str, enter: bool) -> Vec<ActionId> {
        let buffer = Buffer::from_rope_with_source(
            BufferSource::Memory { name: "searched".into() },
            Rope::from_str("one two one\n"),
            None,
        );
        let sent = Arc::new(Recorder::default());
        let mut stage = Stage::new(runtime::env(EditorConfig::default()), buffer, sent.clone());
        stage.act(|editor: &mut Editor, ctx| {
            let command = SearchCommand {
                direction: Direction::Forward,
                count: 1,
                preview: |_, found| Selection::single(found.start, found.end),
                then: ActionInvocation::of::<GotoNextMatch>(()),
                cancelled: ActionInvocation::of::<GotoPrevMatch>(()),
            };
            open_for(editor, ctx, command);
        });
        stage.act(|prompt: &mut SearchPrompt, ctx| {
            prompt.input.set_text(pattern);
            prompt.run(ctx);
            if enter { prompt.commit(&(), ctx) } else { prompt.cancel(&(), ctx) }
                .expect("the prompt closes")
        });
        let unmoved = Selection::point(0);
        stage.act(|editor: &mut Editor, _| {
            assert_eq!(editor.document().selection().primary().from(), unmoved.primary().from());
        });
        sent.take_actions().iter().map(ActionInvocation::action).collect()
    }

    #[test]
    fn a_commands_search_runs_what_finishes_or_drops_it() {
        let (then, cancelled) = (ActionId::of::<GotoNextMatch>(), ActionId::of::<GotoPrevMatch>());
        assert_eq!(command_after("two", true), [then]);
        assert_eq!(command_after("three", true), [cancelled]);
        assert_eq!(command_after("", true), [cancelled], "there is no last search to repeat");
        assert_eq!(command_after("two", false), [cancelled]);
    }

    const SEARCH: PromptMode = PromptMode::Search(Direction::Forward);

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
