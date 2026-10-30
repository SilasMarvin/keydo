//! A snippet being filled in: its tabstops held as marks, Tab moving between them.

use std::any::Any;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering;

use parking_lot::RwLock;
use ratatui::buffer::Buffer as Cells;
use ratatui::layout::Rect;
use ropey::Rope;
use smallvec::SmallVec;

use super::Expansion;
use super::Snippet;
use super::Variable;
use crate::Tendril;
use crate::action::KeydoAction;
use crate::action::WidgetActionOutcome;
use crate::action::WidgetActionResult;
use crate::action::WidgetTarget;
use crate::buffer::core::Buffer;
use crate::buffer::core::BufferSource;
use crate::context::ExecutionContext;
use crate::history::RevisionId;
use crate::mark::MarkId;
use crate::mark::MarkNamespace;
use crate::mark::MarkOptions;
use crate::mode::register_mode;
use crate::register_widget_action_in;
use crate::selection::Range;
use crate::selection::Selection;
use crate::transaction::Assoc;
use crate::transaction::Change;
use crate::transaction::Transaction;
use crate::tui::widget::CurrentWidget;
use crate::tui::widget::CurrentWidgetContext;
use crate::tui::widget::Floatable;
use crate::tui::widget::Focusable;
use crate::tui::widget::Renderable;
use crate::tui::widget::ViewContext;
use crate::tui::widget::WidgetId;
use crate::tui::widget::editor::Editor;
use crate::window::FocusHandle;

/// Where each session's tabstops are, moved through every edit like any mark.
pub struct Tabstops;

impl MarkNamespace for Tabstops {
    const NAME: &'static str = "keydo.snippet.tabstops";
    type Payload = TabstopMark;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TabstopMark {
    session: u64,
    number: u32,
}

/// A snippet's own mode, whose bindings lie over insert mode while its tabstops are filled in.
pub struct SnippetMode;

register_mode! {
    SnippetMode {
        const ID: &'static str = "keydo.snippet";
        const TITLE: &'static str = "Snippet";
        const DESCRIPTION: &'static str = "Filling in a snippet's tabstops.";
        type Widget = SnippetSession;
    }
}

pub struct NextTabstop;

impl KeydoAction for NextTabstop {
    const ID: &'static str = "keydo.next_tabstop";
    const TITLE: &'static str = "Next Tabstop";
    const DESCRIPTION: &'static str = "Select the snippet's next tabstop.";
    const CATEGORY: &'static str = "Editor";
    const SEARCHABLE: bool = false;
    type Params = ();
    type Target = WidgetTarget<SnippetSession>;
}

register_widget_action_in!(NextTabstop, SnippetMode, SnippetSession::next);

pub struct PrevTabstop;

impl KeydoAction for PrevTabstop {
    const ID: &'static str = "keydo.prev_tabstop";
    const TITLE: &'static str = "Previous Tabstop";
    const DESCRIPTION: &'static str = "Select the snippet's previous tabstop.";
    const CATEGORY: &'static str = "Editor";
    const SEARCHABLE: bool = false;
    type Params = ();
    type Target = WidgetTarget<SnippetSession>;
}

register_widget_action_in!(PrevTabstop, SnippetMode, SnippetSession::prev);

static NEXT_SESSION: AtomicU64 = AtomicU64::new(1);

/// The tabstop being filled in grows with what is typed at either end of it, even when empty.
const ACTIVE: MarkOptions = MarkOptions {
    start_assoc: Assoc::Before,
    end_assoc: Assoc::After,
    invalidate: false,
    undo_restore: true,
};

/// The others keep out of what is typed against them.
const WAITING: MarkOptions = MarkOptions {
    start_assoc: Assoc::After,
    end_assoc: Assoc::Before,
    invalidate: false,
    undo_restore: true,
};

/// An overlay, drawing nothing, that moves an editor between one snippet's tabstops.
pub struct SnippetSession {
    id: u64,
    buffer: Arc<RwLock<Buffer>>,
    editor: FocusHandle<Editor>,
    /// The revision that inserted the snippet; undoing it ends the session.
    inserted: RevisionId,
    /// Tabstop numbers in the order Tab visits them, `$0` last.
    order: Vec<u32>,
    current: usize,
}

impl SnippetSession {
    pub(crate) fn next(
        &mut self,
        widget_id: WidgetId,
        _: &(),
        ctx: &mut dyn ExecutionContext,
    ) -> WidgetActionResult<Self> {
        self.go(widget_id, self.current + 1, ctx);
        Ok(WidgetActionOutcome::Done)
    }

    pub(crate) fn prev(
        &mut self,
        widget_id: WidgetId,
        _: &(),
        ctx: &mut dyn ExecutionContext,
    ) -> WidgetActionResult<Self> {
        self.go(widget_id, self.current.saturating_sub(1), ctx);
        Ok(WidgetActionOutcome::Done)
    }

    /// Selects the `index`th tabstop, ending the session at the last.
    fn go(&mut self, widget_id: WidgetId, index: usize, ctx: &mut dyn ExecutionContext) {
        let Some(mut window) = ctx.current_window() else { return };
        let index = index.min(self.order.len() - 1);
        self.current = index;
        if let Some(selection) = self.selection_of(self.order[index]) {
            window.with_focus(self.editor, move |editor| editor.select_to_replace(selection));
        }
        if index == self.order.len() - 1 {
            self.end();
            window.remove_widget(widget_id);
        } else {
            self.activate(self.order[index]);
        }
    }

    /// Gives tabstop `number`'s marks the gravity of the one being filled in, and the rest theirs.
    fn activate(&self, number: u32) {
        let mut buffer = self.buffer.write();
        let tree = buffer.marks.get_mut::<Tabstops>();
        let ours: Vec<(MarkId, u32)> = tree
            .iter()
            .filter_map(|mark| {
                let payload = tree.payload(mark.id)?;
                (payload.session == self.id).then_some((mark.id, payload.number))
            })
            .collect();
        for (id, tabstop) in ours {
            tree.set_options(id, if tabstop == number { ACTIVE } else { WAITING });
        }
    }

    /// Every range tabstop `number` covers now, as a selection.
    fn selection_of(&self, number: u32) -> Option<Selection> {
        let buffer = self.buffer.read();
        let tree = buffer.marks.get::<Tabstops>()?;
        let mut spans = tree
            .iter()
            .filter(|mark| mark.is_valid())
            .filter(|mark| {
                tree.payload(mark.id)
                    .is_some_and(|it| *it == TabstopMark { session: self.id, number })
            })
            .map(|mark| mark.range)
            .peekable();
        spans.peek()?;
        Some(selection(spans))
    }

    /// Whether `cursor` is against one of this session's tabstops, the snippet still in.
    fn holds(&self, cursor: usize) -> bool {
        let buffer = self.buffer.read();
        if !buffer.history.descends_from(self.inserted) {
            return false;
        }
        let Some(tree) = buffer.marks.get::<Tabstops>() else { return false };
        tree.iter().any(|mark| {
            mark.is_valid()
                && tree.payload(mark.id).is_some_and(|it| it.session == self.id)
                && mark.range.start <= cursor
                && cursor <= mark.range.end
        })
    }

    /// Takes the session's tabstops out of the buffer.
    fn end(&self) {
        self.buffer.write().marks.get_mut::<Tabstops>().retain(|_, mark| mark.session != self.id);
    }
}

impl Renderable for SnippetSession {
    /// Ends once the cursor leaves the tabstops, the snippet is undone, or the buffer changes.
    fn settle(&mut self, ctx: &mut dyn ExecutionContext, current: CurrentWidgetContext) {
        let buffer_id = self.buffer.read().id;
        let cursor = ctx.current_window().and_then(|window| {
            let editor = window.read_focus(self.editor)?;
            let shown = editor.document.buffer.read();
            (shown.id == buffer_id)
                .then(|| editor.document.selection().primary().cursor(shown.rope.slice(..)))
        });
        if cursor.is_some_and(|cursor| self.holds(cursor)) {
            return;
        }
        self.end();
        if let CurrentWidget::Focus(this) = current.widget
            && let Some(mut window) = ctx.current_window()
        {
            window.remove_widget(this.id.widget_id());
        }
    }

    fn render(&mut self, _: Rect, _: &mut Cells, _: &ViewContext, _: CurrentWidgetContext) {}

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

/// An overlay: its keys arrive as actions bound in its mode.
impl Focusable for SnippetSession {}

impl Floatable for SnippetSession {
    fn floating_area(&self, _full: Rect) -> Rect {
        Rect::default()
    }
}

impl Drop for SnippetSession {
    /// Takes the tabstops out when the editor leaving its mode removes the session unsettled.
    fn drop(&mut self) {
        match self.buffer.try_write() {
            Some(mut buffer) => {
                buffer.marks.get_mut::<Tabstops>().retain(|_, mark| mark.session != self.id)
            }
            None => tracing::warn!(session = self.id, "buffer busy; its tabstop marks are left in"),
        }
    }
}

/// Applies sorted `changes` as one edit, the one at `at` inserting `snippet`; false if refused.
pub fn insert(
    editor: &mut Editor,
    editor_id: WidgetId,
    mut changes: Vec<Change>,
    at: usize,
    snippet: &Snippet,
    ctx: &mut dyn ExecutionContext,
) -> bool {
    let (transaction, expansion, landed) = {
        let buffer = editor.document.buffer.read();
        let len = buffer.rope.len_chars();
        let apart = changes.windows(2).all(|pair| pair[0].1 <= pair[1].0);
        let fits = changes.iter().all(|&(from, to, _)| from <= to && to <= len);
        let Some(&(start, _, _)) = changes.get(at).filter(|_| apart && fits) else {
            return false;
        };
        let replaced = editor.document.selection().primary();
        let selected = buffer.rope.slice(replaced.from()..replaced.to()).to_string();
        let expansion = expand_at(snippet, &buffer, start, &selected);
        changes[at].2 =
            (!expansion.text.is_empty()).then(|| Tendril::from(expansion.text.as_str()));
        // Where the snippet's text starts once the changes before it are in.
        let landed = changes[..at].iter().fold(start, |landed, (from, to, text)| {
            let inserted = text.as_ref().map_or(0, |text| text.chars().count());
            landed + inserted - (to - from)
        });
        (Transaction::change(&buffer.rope, changes.into_iter()), expansion, landed)
    };
    if !editor.apply_change(transaction, ctx.runtime()) {
        return false;
    }

    let spans: Vec<(u32, keydo_stdx::range::Range)> = expansion
        .tabstops
        .iter()
        .flat_map(|tabstop| {
            tabstop.ranges.iter().map(move |range| {
                (
                    tabstop.number,
                    keydo_stdx::range::Range {
                        start: landed + range.start,
                        end: landed + range.end,
                    },
                )
            })
        })
        .collect();
    let order: Vec<u32> = expansion.tabstops.iter().map(|tabstop| tabstop.number).collect();
    let first =
        selection(spans.iter().filter(|(number, _)| *number == order[0]).map(|(_, span)| *span));
    let anchor = ctx
        .current_window()
        .and_then(|window| window.focused_widget().typed::<Editor>())
        .filter(|anchor| anchor.handle.id().widget_id() == editor_id);
    let (Some(anchor), true) = (anchor, order.len() > 1) else {
        // With nothing to move between the tabstops, the cursor goes to the last.
        let last = order.last().copied().unwrap_or(0);
        let ends = spans.iter().filter(|(number, _)| *number == last).map(|(_, span)| *span);
        editor.set_selection(selection(ends));
        return true;
    };
    editor.select_to_replace(first);

    let id = NEXT_SESSION.fetch_add(1, Ordering::Relaxed);
    let inserted = {
        let mut buffer = editor.document.buffer.write();
        let marks = spans.into_iter().map(|(number, span)| {
            let options = if number == order[0] { ACTIVE } else { WAITING };
            (span, options, TabstopMark { session: id, number })
        });
        buffer.marks.get_mut::<Tabstops>().extend_with(marks);
        buffer.history.current_revision()
    };
    let session = SnippetSession {
        id,
        buffer: Arc::clone(&editor.document.buffer),
        editor: anchor.handle,
        inserted,
        order,
        current: 0,
    };
    if let Some(mut window) = ctx.current_window() {
        window.add_floating_overlay::<SnippetMode, _>(anchor, session, 230);
    }
    true
}

/// `spans` as a selection, the first primary.
fn selection(spans: impl Iterator<Item = keydo_stdx::range::Range>) -> Selection {
    let ranges: SmallVec<[Range; 1]> = spans.map(|span| Range::new(span.start, span.end)).collect();
    Selection::new(ranges, 0)
}

/// `snippet` expanded for the line `start` is on in `buffer`, with `selected` selected.
fn expand_at(snippet: &Snippet, buffer: &Buffer, start: usize, selected: &str) -> Expansion {
    let rope = &buffer.rope;
    let line = rope.char_to_line(start);
    let indent: String =
        rope.line(line).chars().take_while(|char| *char == ' ' || *char == '\t').collect();
    let path = match &buffer.source {
        BufferSource::File { path, .. } => Some(path.as_path()),
        BufferSource::Memory { .. } => None,
    };
    snippet.expand(&indent, buffer.line_ending.as_str(), |name| {
        variable(name, rope, path, line, selected)
    })
}

/// The TextMate variable `name` where a snippet goes in on `line`, with `selected` selected.
fn variable(name: &str, rope: &Rope, path: Option<&Path>, line: usize, selected: &str) -> Variable {
    let file = |part: Option<String>| part.map_or(Variable::Unset, Variable::Set);
    match name {
        "TM_SELECTED_TEXT" => Variable::Set(selected.to_string()),
        "TM_CURRENT_LINE" => {
            Variable::Set(rope.line(line).to_string().trim_end_matches(['\r', '\n']).to_string())
        }
        "TM_LINE_INDEX" => Variable::Set(line.to_string()),
        "TM_LINE_NUMBER" => Variable::Set((line + 1).to_string()),
        "TM_FILENAME" => {
            file(path.and_then(|path| Some(path.file_name()?.to_string_lossy().into())))
        }
        "TM_FILENAME_BASE" => {
            file(path.and_then(|path| Some(path.file_stem()?.to_string_lossy().into())))
        }
        "TM_DIRECTORY" => file(path.and_then(|path| Some(path.parent()?.display().to_string()))),
        "TM_FILEPATH" => file(path.map(|path| path.display().to_string())),
        _ => Variable::Unknown,
    }
}

#[cfg(test)]
mod tests;
