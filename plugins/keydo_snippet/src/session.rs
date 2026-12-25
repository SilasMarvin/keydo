//! A snippet being filled in: its tabstops held as marks, Tab moving between them.

use std::path::Path;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering;

use keydo_core::Tendril;
use keydo_core::action::Action;
use keydo_core::attachment::Attachment;
use keydo_core::attachment::AttachmentFlow;
use keydo_core::attachment::AttachmentTarget;
use keydo_core::attachment::Lifetime;
use keydo_core::buffer::core::Buffer;
use keydo_core::buffer::shared::SharedBuffer;
use keydo_core::context::CtxMut;
use keydo_core::context::InWindow;
use keydo_core::context::Of;
use keydo_core::history::RevisionId;
use keydo_core::indent::Indentation;
use keydo_core::mark::MarkId;
use keydo_core::mark::MarkNamespace;
use keydo_core::mark::MarkOptions;
use keydo_core::register_action;
use keydo_core::selection::Range;
use keydo_core::selection::Selection;
use keydo_core::transaction::Assoc;
use keydo_core::transaction::Change;
use keydo_core::transaction::Transaction;
use keydo_core::tui::widget::editor::Editor;
use ropey::Rope;
use smallvec::SmallVec;

use super::Expansion;
use super::Indent;
use super::Snippet;
use super::Variable;

/// Where each session's tabstops are, moved through every edit like any mark.
pub struct Tabstops;

impl MarkNamespace for Tabstops {
    const NAME: &'static str = "snippet.tabstops";
    type Payload = TabstopMark;
}

/// The session a tabstop mark belongs to, and the tabstop's number.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TabstopMark {
    session: u64,
    number: u32,
}

pub struct GotoNextTabstop;

impl Action for GotoNextTabstop {
    const ID: &'static str = "keydo_snippet.goto_next_tabstop";
    const TITLE: &'static str = "Go to Next Tabstop";
    const DESCRIPTION: &'static str = "Select the snippet's next tabstop.";
    const CATEGORY: &'static str = "Snippet";
    const SEARCHABLE: bool = false;
    type Params = ();
    type Target = AttachmentTarget<SnippetSession>;
}

register_action!(GotoNextTabstop, SnippetSession::next);

pub struct GotoPrevTabstop;

impl Action for GotoPrevTabstop {
    const ID: &'static str = "keydo_snippet.goto_prev_tabstop";
    const TITLE: &'static str = "Go to Previous Tabstop";
    const DESCRIPTION: &'static str = "Select the snippet's previous tabstop.";
    const CATEGORY: &'static str = "Snippet";
    const SEARCHABLE: bool = false;
    type Params = ();
    type Target = AttachmentTarget<SnippetSession>;
}

register_action!(GotoPrevTabstop, SnippetSession::prev);

static NEXT_SESSION: AtomicU64 = AtomicU64::new(1);

/// The tabstop being filled in grows with what is typed at either end of it, even when empty.
const ACTIVE: MarkOptions =
    MarkOptions::new().with_start_assoc(Assoc::Before).with_end_assoc(Assoc::After);

/// The others keep out of what is typed against them.
const WAITING: MarkOptions = MarkOptions::new();

/// Moves the editor it is attached to between one snippet's tabstops.
pub struct SnippetSession {
    id: u64,
    buffer: SharedBuffer,
    /// The revision that inserted the snippet; undoing it ends the session.
    inserted: RevisionId,
    /// Tabstop numbers in the order Tab visits them, `$0` last.
    order: Vec<u32>,
    current: usize,
}

impl SnippetSession {
    pub(crate) fn next(
        &mut self,
        editor: &mut Editor,
        _: &(),
        _: &mut CtxMut<'_, Of<Editor>>,
    ) -> anyhow::Result<AttachmentFlow> {
        Ok(self.go(editor, self.current + 1))
    }

    pub(crate) fn prev(
        &mut self,
        editor: &mut Editor,
        _: &(),
        _: &mut CtxMut<'_, Of<Editor>>,
    ) -> anyhow::Result<AttachmentFlow> {
        Ok(self.go(editor, self.current.saturating_sub(1)))
    }

    /// Selects the `index`th tabstop, ending the session at the last.
    fn go(&mut self, editor: &mut Editor, index: usize) -> AttachmentFlow {
        let index = index.min(self.order.len() - 1);
        self.current = index;
        if let Some(selection) = self.selection_of(self.order[index]) {
            editor.select_to_replace(selection);
        }
        if index == self.order.len() - 1 {
            return AttachmentFlow::Detach;
        }
        self.activate(self.order[index]);
        AttachmentFlow::Keep
    }

    /// Gives tabstop `number`'s marks the gravity of the one being filled in, and the rest theirs.
    fn activate(&self, number: u32) {
        let mut buffer = self.buffer.write();
        let tree = buffer.marks_mut().get_mut::<Tabstops>();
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
        let tree = buffer.marks().get::<Tabstops>()?;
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
        if !buffer.history().descends_from(self.inserted) {
            return false;
        }
        let Some(tree) = buffer.marks().get::<Tabstops>() else { return false };
        tree.iter().any(|mark| {
            mark.is_valid()
                && tree.payload(mark.id).is_some_and(|it| it.session == self.id)
                && mark.range.start <= cursor
                && cursor <= mark.range.end
        })
    }
}

impl Attachment for SnippetSession {
    const TITLE: &'static str = "Snippet";
    type Widget = Editor;

    /// Ends once the cursor leaves its tabstops, the snippet is undone, or its buffer is not shown.
    fn settle(&mut self, editor: &mut Editor, _: &mut CtxMut<'_, Of<Editor>>) -> AttachmentFlow {
        let buffer_id = self.buffer.read().id();
        let shown = editor.document().buffer().read();
        let cursor = (shown.id() == buffer_id)
            .then(|| editor.document().selection().primary().cursor(shown.rope().slice(..)));
        drop(shown);
        if cursor.is_some_and(|cursor| self.holds(cursor)) {
            return AttachmentFlow::Keep;
        }
        AttachmentFlow::Detach
    }

    /// Takes the session's tabstops out of the buffer.
    fn detached(self, _: &mut CtxMut<'_, InWindow>) {
        self.buffer
            .write()
            .marks_mut()
            .get_mut::<Tabstops>()
            .retain(|_, mark| mark.session != self.id);
    }
}

/// How [`insert`] indents a snippet's lines after its first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Indenting {
    /// As the snippet writes them.
    AsIs,
    /// Like the line it goes in on, as [`Indent::Adjusted`] says.
    Adjusted,
}

/// Applies sorted `changes` as one edit, the one at `at` inserting `snippet`, its lines indented
/// as `indenting` says; false if refused.
pub fn insert(
    editor: &mut Editor,
    mut changes: Vec<Change>,
    at: usize,
    snippet: &Snippet,
    indenting: Indenting,
    ctx: &mut CtxMut<'_, Of<Editor>>,
) -> bool {
    let (transaction, expansion, landed) = {
        let buffer = editor.document().buffer().read();
        let len = buffer.rope().len_chars();
        let apart = changes.windows(2).all(|pair| pair[0].1 <= pair[1].0);
        let fits = changes.iter().all(|&(from, to, _)| from <= to && to <= len);
        let Some(&(start, _, _)) = changes.get(at).filter(|_| apart && fits) else {
            return false;
        };
        let replaced = editor.document().selection().primary();
        let selected = buffer.rope().slice(replaced.from()..replaced.to()).to_string();
        let indentation =
            (indenting == Indenting::Adjusted).then(|| buffer.indentation(&ctx.config().editor));
        let expansion = expand_at(snippet, &buffer, indentation, start, &selected);
        changes[at].2 =
            (!expansion.text.is_empty()).then(|| Tendril::from(expansion.text.as_str()));
        // Where the snippet's text starts once the changes before it are in.
        let landed = changes[..at].iter().fold(start, |landed, (from, to, text)| {
            let inserted = text.as_ref().map_or(0, |text| text.chars().count());
            landed + inserted - (to - from)
        });
        (Transaction::change(buffer.rope(), changes.into_iter()), expansion, landed)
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
    let anchor =
        ctx.focused_widget().typed::<Editor>().filter(|anchor| anchor.handle() == ctx.handle());
    let (Some(anchor), true) = (anchor, order.len() > 1) else {
        // With no session to move between the tabstops, the cursor goes to the last.
        let last = order.last().copied().unwrap_or(0);
        let ends = spans.iter().filter(|(number, _)| *number == last).map(|(_, span)| *span);
        editor.set_selection(selection(ends));
        return true;
    };
    editor.select_to_replace(first);

    let id = NEXT_SESSION.fetch_add(1, Ordering::Relaxed);
    let inserted = {
        let mut buffer = editor.document().buffer().write();
        let marks = spans.into_iter().map(|(number, span)| {
            let options = if number == order[0] { ACTIVE } else { WAITING };
            (span, options, TabstopMark { session: id, number })
        });
        buffer.marks_mut().get_mut::<Tabstops>().extend_with(marks);
        buffer.history().current_revision()
    };
    let session = SnippetSession {
        id,
        buffer: editor.document().buffer().clone(),
        inserted,
        order,
        current: 0,
    };
    ctx.attach(anchor, session, Lifetime::WhileInMode);
    true
}

/// `spans` as a selection, the first primary.
fn selection(spans: impl Iterator<Item = keydo_stdx::range::Range>) -> Selection {
    let ranges: SmallVec<[Range; 1]> = spans.map(|span| Range::new(span.start, span.end)).collect();
    Selection::new(ranges, 0)
}

/// `snippet` expanded for the line `start` is on in `buffer`, with `selected` selected; its lines
/// adjusted to `indentation`, or as written without one.
fn expand_at(
    snippet: &Snippet,
    buffer: &Buffer,
    indentation: Option<Indentation>,
    start: usize,
    selected: &str,
) -> Expansion {
    let rope = buffer.rope();
    let line = rope.char_to_line(start);
    let indent: String =
        rope.line(line).chars().take_while(|char| *char == ' ' || *char == '\t').collect();
    let indent = match indentation {
        Some(indentation) => Indent::Adjusted { line_indent: &indent, indentation },
        None => Indent::AsIs,
    };
    let path = buffer.source().path();
    snippet.expand(indent, buffer.line_ending().as_str(), |name| {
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
