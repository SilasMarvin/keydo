//! Insert sessions: what is typed between a command and `Esc`, which `.` and a count repeat.

use keydo_core::history::RevisionId;
use keydo_core::line_ending::normalize_line_endings;
use keydo_core::selection::Range;
use keydo_core::selection::Selection;
use keydo_core::transaction::Assoc;
use keydo_core::tui::widget::editor::Editor;

use crate::EditorInsert;
use crate::carets::with_text;
use crate::change::Change;
use crate::change::ChangeKind;
use crate::change::InsertAt;
use crate::change::Typed;
use crate::edit::Edit;
use crate::edit::apply;
use crate::edit::block::collapse;
use crate::edit::finish;
use crate::edit::group;
use crate::edit::registers::read_register;
use crate::edit::set_points;
use crate::edit::typing::TypingPlace;
use crate::engine::EditorCtx;
use crate::engine::finish_at;
use crate::engine::revision;
use crate::engine::set_mode;
use crate::operator::Operator;
use crate::state::InsertSession;
use crate::state::shared;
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

/// Starts insert mode at the editor's cursors, or types what `change` typed the first time. A
/// block's change then leaves the cursor at `home`.
pub(crate) fn type_or_repeat(
    editor: &mut Editor,
    ctx: &mut EditorCtx<'_>,
    change: Change,
    undo_to: RevisionId,
    home: Option<usize>,
) {
    if let Some(typed) = change.typed.clone() {
        type_again(editor, ctx, &typed);
        end_insert(editor, ctx, change, undo_to, home);
        return;
    }
    start_session(editor, ctx, change, undo_to, home, false);
    set_mode::<EditorInsert>(ctx);
}

fn start_session(
    editor: &Editor,
    ctx: &mut EditorCtx<'_>,
    change: Change,
    undo_to: RevisionId,
    home: Option<usize>,
    continues: bool,
) {
    // Something other than `Esc` may have left insert mode.
    if let Some(left) = window(ctx, |state| state.insert.take())
        && let Some(buffer) = ctx.buffers().get(left.buffer)
    {
        left.place.unmark(&mut buffer.write());
    }
    let mut buffer = editor.document().buffer().write();
    let place = TypingPlace::mark(&mut buffer, editor.document().selection());
    let session = InsertSession { buffer: buffer.id(), undo_to, place, change, home, continues };
    drop(buffer);
    window(ctx, |state| state.insert = Some(session));
}

/// Types what was typed before at every cursor, deleting what was deleted around it.
fn type_again(editor: &mut Editor, ctx: &EditorCtx<'_>, typed: &Typed) {
    let Typed { text, deleted_before, deleted_after } = typed;
    if typed.is_empty() {
        return;
    }
    let selection = editor.document().selection();
    let primary = selection.primary_index();
    let at: Vec<usize> = selection.iter().map(|range| range.head).collect();
    let edits = with_text(editor, |shown| {
        let shown = shown.while_typing();
        let edit = |at: &usize| {
            let line = shown.line_of(*at);
            let start = at.saturating_sub(*deleted_before).max(shown.line_start(line));
            let end = (at + deleted_after).min(shown.line_end(line)).max(*at);
            (start, end, (!text.is_empty()).then(|| text.as_str().into()))
        };
        at.iter().map(edit).collect()
    });
    let cursors = apply(editor, ctx, edits, &at, Assoc::After);
    set_points(editor, cursors, primary);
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

/// Leaves insert mode: types a counted insert's other copies, and remembers what was typed.
pub(crate) fn exit_insert(editor: &mut Editor, ctx: &mut EditorCtx<'_>) {
    match close_session(editor, ctx) {
        Some(Closed { change, undo_to, home }) => end_insert(editor, ctx, change, undo_to, home),
        None => step_back(editor, ctx),
    }
}

/// Ends the typing so far, as moving the cursor in insert mode does, and starts anew after `go`.
pub(crate) fn interrupt_insert(
    editor: &mut Editor,
    ctx: &mut EditorCtx<'_>,
    go: impl FnOnce(&mut Editor, &mut EditorCtx<'_>),
) {
    let origin = editor.document().selection().clone();
    go(editor, ctx);
    let mut moved = editor.document().selection().clone();
    editor.set_selection(origin.clone());
    if origin.iter().map(|range| range.head).eq(moved.iter().map(|range| range.head)) {
        return;
    }
    if let Some(Closed { change, undo_to, .. }) = close_session(editor, ctx) {
        let blockwise = change.kind.is_blockwise();
        group(editor, undo_to, blockwise);
        shared(ctx, |state| state.last_change = Some(change));
        if blockwise {
            moved = Selection::point(moved.primary().head);
        }
    }
    editor.set_selection(moved);
    let kind = ChangeKind::Insert(InsertAt::Cursor);
    let change = Change { kind, count: None, register: None, typed: None };
    start_session(editor, ctx, change, revision(editor), None, true);
}

/// An insert session that has ended.
struct Closed {
    /// With what was typed.
    change: Change,
    undo_to: RevisionId,
    home: Option<usize>,
}

/// Ends the insert session, if there is one that did anything to repeat.
fn close_session(editor: &Editor, ctx: &mut EditorCtx<'_>) -> Option<Closed> {
    let session = window(ctx, |state| state.insert.take())?;
    let shown = editor.document().buffer().read().id();
    let buffer = ctx.buffers().get(session.buffer)?;
    let mut buffer = buffer.write();
    let cursor = editor.document().selection().primary().head;
    let typed = (shown == session.buffer).then(|| session.place.typed(&buffer, cursor));
    session.place.unmark(&mut buffer);
    let typed = typed??;
    if session.continues && typed.is_empty() {
        // Typing that was deleted again made revisions all the same.
        drop(buffer);
        group(editor, session.undo_to, false);
        return None;
    }
    let typed = Some(typed);
    let change = Change { typed, ..session.change };
    Some(Closed { change, undo_to: session.undo_to, home: session.home })
}

fn end_insert(
    editor: &mut Editor,
    ctx: &mut EditorCtx<'_>,
    change: Change,
    undo_to: RevisionId,
    home: Option<usize>,
) {
    let typed = change.typed.clone().unwrap_or_default();
    let more = change.count.unwrap_or(1) - 1;
    match change.kind {
        ChangeKind::Insert(InsertAt::NewLineBelow | InsertAt::NewLineAbove) if more > 0 => {
            let buffer = editor.document().buffer().read();
            let ending = buffer.line_ending().as_str();
            let text = Text::new(buffer.rope().slice(..));
            let cursor = editor.document().selection().primary().head;
            // What the new line began with, as indentation or a comment's marker.
            let began = cursor.saturating_sub(typed.text.chars().count());
            let prefix = text.string(text.line_start(text.line_of(began)), began);
            let copies = format!("{ending}{prefix}{}", typed.text).repeat(more);
            drop(buffer);
            insert_at_cursors(editor, ctx, &copies);
        }
        ChangeKind::Insert(_) | ChangeKind::InsertBlock { .. } if more > 0 => {
            if typed.deleted_before == 0 && typed.deleted_after == 0 {
                insert_at_cursors(editor, ctx, &typed.text.repeat(more));
            } else {
                (0..more).for_each(|_| type_again(editor, ctx, &typed));
            }
        }
        ChangeKind::Operate { operator: Operator::Change, .. }
            if typed.is_empty() && !change.kind.is_blockwise() =>
        {
            drop_unused_indent(editor, ctx);
        }
        _ => {}
    }
    step_back(editor, ctx);
    if change.kind.is_blockwise() {
        collapse(editor, home.filter(|_| !typed.is_empty()));
    }
    finish(editor, ctx, change, undo_to);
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

/// How much each cursor has typed since insert mode began.
fn typed_so_far(editor: &Editor, ctx: &mut EditorCtx<'_>) -> usize {
    let cursor = editor.document().selection().primary().head;
    let buffer = editor.document().buffer().read();
    let typed = window(ctx, |state| state.insert.as_ref()?.place.typed(&buffer, cursor));
    typed.map_or(0, |typed| typed.text.chars().count())
}

/// Deletes back from each cursor to where `to` says, while in insert mode. What was typed goes
/// first, and what was there before only once none of that is left.
pub(crate) fn delete_back(
    editor: &mut Editor,
    ctx: &mut EditorCtx<'_>,
    to: impl Fn(Text, usize) -> usize,
) {
    let typed = typed_so_far(editor, ctx);
    let selection = editor.document().selection().clone();
    let edits: Vec<Edit> = with_text(editor, |text| {
        let text = text.while_typing();
        let edit = |range: &Range| {
            let start = to(text, range.head);
            let typed_from = range.head.saturating_sub(typed);
            let start = if typed > 0 { start.max(typed_from) } else { start };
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
