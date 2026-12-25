//! Insert mode, from the command that enters it to `Esc`, which one undo takes back.

use keydo_core::history::RevisionId;
use keydo_core::line_ending::normalize_line_endings;
use keydo_core::selection::Range;
use keydo_core::transaction::Assoc;
use keydo_core::tui::widget::editor::Editor;

use crate::EditorInsert;
use crate::carets::with_text;
use crate::change::InsertAt;
use crate::edit::Edit;
use crate::edit::apply;
use crate::edit::block::collapse;
use crate::edit::group;
use crate::edit::registers::read_register;
use crate::edit::set_points;
use crate::engine::EditorCtx;
use crate::engine::finish_at;
use crate::engine::revision;
use crate::engine::set_mode;
use crate::state::Entered;
use crate::state::InsertSession;
use crate::state::window;
use crate::text::Text;

/// Puts the cursors where `at` starts typing, on a new line when it opens one.
pub(crate) fn place_insert(
    editor: &mut Editor,
    ctx: &EditorCtx<'_>,
    at: InsertAt,
    cursors: &[usize],
    primary: usize,
) {
    let places = with_text(editor, |text| {
        let place = |from: &usize| {
            let line = text.line_of(*from);
            match at {
                InsertAt::AfterCursor if !text.is_line_end(*from) => text.next(*from),
                InsertAt::FirstNonBlank => text.indent_end(line),
                InsertAt::LineEnd => text.line_end(line),
                _ => *from,
            }
        };
        cursors.iter().map(place).collect()
    });
    set_points(editor, places, primary);
    let config = ctx.config();
    match at {
        InsertAt::NewLineBelow => editor.open_line_below(1, &config.editor, ctx.runtime()),
        InsertAt::NewLineAbove => editor.open_line_above(1, &config.editor, ctx.runtime()),
        _ => {}
    }
}

fn insert_at_cursors(editor: &mut Editor, ctx: &EditorCtx<'_>, text: &str) {
    if text.is_empty() {
        return;
    }
    let selection = editor.document().selection();
    let (primary, at) = (selection.primary_index(), selection.iter().map(|range| range.head));
    let at: Vec<usize> = at.collect();
    let edits = at.iter().map(|at| (*at, *at, Some(text.into()))).collect();
    let cursors = apply(editor, ctx, edits, &at, Assoc::After);
    set_points(editor, cursors, primary);
}

/// Starts insert mode at the editor's cursors.
pub(crate) fn start_insert(
    editor: &Editor,
    ctx: &mut EditorCtx<'_>,
    undo_to: RevisionId,
    entered: Entered,
) {
    let buffer = editor.document().buffer().read().id();
    let session = InsertSession { buffer, undo_to, began: revision(editor), entered };
    window(ctx, |state| state.insert = Some(session));
    set_mode::<EditorInsert>(ctx);
}

/// Leaves insert mode.
pub(crate) fn exit_insert(editor: &mut Editor, ctx: &mut EditorCtx<'_>) {
    let Some(session) = take_session(editor, ctx) else {
        step_back(editor, ctx);
        return;
    };
    let has_typed = revision(editor) != session.began;
    if session.entered == Entered::Change && !has_typed {
        drop_unused_indent(editor, ctx);
    }
    step_back(editor, ctx);
    let home = match session.entered {
        Entered::Block { home } => Some(home.filter(|_| has_typed)),
        _ => None,
    };
    if let Some(home) = home {
        collapse(editor, home);
    }
    group(editor, session.undo_to, home.is_some());
}

/// Moves the cursors in insert mode as `go` does, which ends what one undo takes back.
pub(crate) fn move_in_insert(
    editor: &mut Editor,
    ctx: &mut EditorCtx<'_>,
    go: impl FnOnce(&mut Editor, &mut EditorCtx<'_>),
) {
    let heads = |editor: &Editor| -> Vec<usize> {
        editor.document().selection().iter().map(|range| range.head).collect()
    };
    let before = heads(editor);
    go(editor, ctx);
    if heads(editor) == before {
        return;
    }
    if let Some(session) = take_session(editor, ctx) {
        let blockwise = matches!(session.entered, Entered::Block { .. });
        group(editor, session.undo_to, blockwise);
        if blockwise {
            let cursor = editor.document().selection().primary().head;
            set_points(editor, vec![cursor], 0);
        }
    }
    start_insert(editor, ctx, revision(editor), Entered::Insert);
}

/// Ends the insert session, if the editor still shows its buffer.
fn take_session(editor: &Editor, ctx: &mut EditorCtx<'_>) -> Option<InsertSession> {
    let shown = editor.document().buffer().read().id();
    window(ctx, |state| state.insert.take()).filter(|session| session.buffer == shown)
}

/// Empties the lines `c` left only the indentation of, once nothing was typed after it.
fn drop_unused_indent(editor: &mut Editor, ctx: &EditorCtx<'_>) {
    let selection = editor.document().selection().clone();
    let edits: Vec<Edit> = with_text(editor, |text| {
        let edit = |range: &Range| {
            let line = text.line_of(range.head);
            let (start, end) = (text.line_start(line), text.line_end(line));
            (range.head == end && start < end && text.is_in_indent(end))
                .then_some((start, end, None))
        };
        selection.iter().filter_map(edit).collect()
    });
    let at: Vec<_> = selection.iter().map(|range| range.head).collect();
    let cursors = apply(editor, ctx, edits, &at, Assoc::Before);
    set_points(editor, cursors, selection.primary_index());
}

/// Goes to normal mode with each cursor on the character before it.
fn step_back(editor: &mut Editor, ctx: &mut EditorCtx<'_>) {
    let selection = editor.document().selection().clone();
    let cursors: Vec<_> = with_text(editor, |text| {
        let back = |range: &Range| {
            if text.is_line_start(range.head) { range.head } else { text.prev(range.head) }
        };
        selection.iter().map(back).collect()
    });
    finish_at(editor, ctx, cursors, selection.primary_index());
}

/// Inserts a register's text while in insert mode.
pub(crate) fn insert_register(editor: &mut Editor, ctx: &mut EditorCtx<'_>, name: char) {
    let Some(yanked) = read_register(ctx, Some(name)) else { return };
    let line_ending = editor.document().buffer().read().line_ending();
    let text = normalize_line_endings(&yanked.text(), line_ending).into_owned();
    insert_at_cursors(editor, ctx, &text);
}

/// Deletes back from each cursor to where `to` says, while in insert mode.
pub(crate) fn delete_back(
    editor: &mut Editor,
    ctx: &mut EditorCtx<'_>,
    to: impl Fn(Text, usize) -> usize,
) {
    let selection = editor.document().selection().clone();
    let edits: Vec<Edit> = with_text(editor, |text| {
        let text = text.while_typing();
        let edit = |range: &Range| {
            let start = to(text, range.head);
            // At a line's start there is only the line end before it to take.
            let start = if start == range.head { text.prev(range.head) } else { start };
            (start, range.head, None)
        };
        selection.iter().map(edit).collect()
    });
    let at: Vec<_> = selection.iter().map(|range| range.head).collect();
    let cursors = apply(editor, ctx, edits, &at, Assoc::Before);
    set_points(editor, cursors, selection.primary_index());
}
