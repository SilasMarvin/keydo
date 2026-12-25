//! Changing text. Every change is a [`Change`], so `.` runs the same code as the keys did.

pub(crate) mod block;
pub(crate) mod join;
pub(crate) mod number;
pub(crate) mod operate;
pub(crate) mod paste;
pub(crate) mod registers;
pub(crate) mod session;
pub(crate) mod typing;
pub(crate) mod undo;

use keydo_core::Tendril;
use keydo_core::extensions::Extensible;
use keydo_core::history::RevisionId;
use keydo_core::selection::Range;
use keydo_core::selection::Selection;
use keydo_core::transaction::Assoc;
use keydo_core::transaction::Transaction;
use keydo_core::tui::widget::editor::Editor;

use crate::carets::Carets;
use crate::carets::Shape;
use crate::carets::carets;
use crate::carets::set_carets;
use crate::carets::tab_width;
use crate::carets::with_text;
use crate::change::Change;
use crate::change::ChangeKind;
use crate::edit::block::beside;
use crate::edit::block::insert;
use crate::edit::block::operate_on_block;
use crate::edit::block::paste_block;
use crate::edit::block::sized_block;
use crate::edit::join::join;
use crate::edit::number::add;
use crate::edit::operate::Taken;
use crate::edit::operate::apply_operator;
use crate::edit::operate::column;
use crate::edit::operate::recase;
use crate::edit::paste::paste;
use crate::edit::registers::read_register;
use crate::edit::session::place_insert;
use crate::edit::session::type_or_repeat;
use crate::engine::EditorCtx;
use crate::engine::finish_at;
use crate::engine::operated_from;
use crate::engine::revision;
use crate::engine::take_pending;
use crate::engine::vertical;
use crate::motion::Motion;
use crate::operator::Case;
use crate::operator::Target;
use crate::operator::rows_span;
use crate::state::Caret;
use crate::state::LINE_ENDS;
use crate::state::UndoGroup;
use crate::state::UndoGroups;
use crate::state::shared;

pub(crate) type Edit = (usize, usize, Option<Tendril>);

/// Applies `edits`, one or more for each cursor in order, and gives the text position each of
/// `keep` ends up at, before anything inserted there.
pub(crate) fn apply(
    editor: &mut Editor,
    ctx: &EditorCtx<'_>,
    edits: Vec<Edit>,
    keep: &[usize],
    assoc: Assoc,
) -> Vec<usize> {
    let edits = without_overlaps(edits);
    let kept = positions_after(&edits, keep, assoc);
    let transaction = {
        let buffer = editor.document().buffer().read();
        Transaction::change(buffer.rope(), edits.into_iter())
    };
    if !transaction.changes().is_empty() {
        editor.apply_change(transaction, ctx.runtime());
    }
    kept
}

/// Where `edits` leave each of `keep`. A change set cannot say, as it joins what two edits that
/// touch insert.
fn positions_after(edits: &[Edit], keep: &[usize], assoc: Assoc) -> Vec<usize> {
    let inserted = |edit: &Edit| edit.2.as_ref().map_or(0, |text| text.chars().count());
    // How far each edit is moved by those before it, and then the text past them all.
    let mut shift = 0;
    let mut shifts = vec![shift];
    for edit in edits {
        shift += inserted(edit) as isize - (edit.1 - edit.0) as isize;
        shifts.push(shift);
    }
    let goes_after = assoc == Assoc::After;
    let after = |&pos: &usize| {
        let passed = edits.partition_point(|&(start, end, _)| {
            end < pos || end == pos && (start < pos || goes_after)
        });
        let moved = |pos: usize| pos.saturating_add_signed(shifts[passed]);
        match edits.get(passed) {
            Some(edit) if edit.0 < pos || (edit.0 == pos && goes_after) => {
                moved(edit.0) + if goes_after { inserted(edit) } else { 0 }
            }
            _ => moved(pos),
        }
    };
    keep.iter().map(after).collect()
}

/// Leaves text that several cursors close together change to the first of them.
fn without_overlaps(mut edits: Vec<Edit>) -> Vec<Edit> {
    edits.sort_by_key(|(start, ..)| *start);
    let mut changed_to = 0_usize;
    edits.retain_mut(|(start, end, text)| {
        let overlap = changed_to.saturating_sub(*start);
        if overlap > 0 {
            if start < end && *end <= changed_to {
                return false;
            }
            if start < end {
                // The text of a longer edit stands for its characters one by one.
                *text = text.take().map(|text| text.chars().skip(overlap).collect());
            }
            *start = changed_to;
            *end = changed_to.max(*end);
        }
        changed_to = *end;
        true
    });
    edits
}

/// Makes a change typed in normal mode, or again by `.`, which `change` then already holds the
/// typed text of.
pub(crate) fn make(editor: &mut Editor, ctx: &mut EditorCtx<'_>, change: Change) {
    let undo_to = revision(editor);
    let carets = carets(editor, ctx);
    let cursors: Vec<usize> = carets.all.iter().map(|caret| caret.cursor).collect();
    let primary = carets.primary;
    let count = change.count;
    match change.kind {
        ChangeKind::Operate { target: Target::Block(size), .. } => {
            let block = sized_block(editor, ctx, cursors[primary], size);
            operate_on_block(editor, ctx, change, block, undo_to);
            return;
        }
        ChangeKind::InsertBlock { size, append } => {
            let block = sized_block(editor, ctx, cursors[primary], size);
            insert(editor, ctx, change, block, append, undo_to);
            return;
        }
        ChangeKind::Operate { operator, target } => {
            let tab_width = tab_width(editor, ctx);
            let mut taken = Vec::new();
            for (from, caret) in cursors.into_iter().zip(&carets.all) {
                let span = if let Target::Motion(Motion::Rows(direction)) = target {
                    let rows = count.unwrap_or(1);
                    let (to, _) = vertical(editor, ctx, *caret, direction, rows, true);
                    with_text(editor, |text| rows_span(text, from, text.on_char(to), operator))
                } else {
                    with_text(editor, |text| target.span(text, from, count, operator))
                };
                let Some(span) = span else { continue };
                let cursor =
                    operated_from(editor, ctx, *caret, operator, target, count, span.start);
                let column = with_text(editor, |text| {
                    target.column(text, from, count, operator, column(text, caret, tab_width))
                });
                taken.push(Taken { span, cursor, column, missing: 0 });
            }
            if taken.is_empty() {
                // Like `2$`, `2D` on the last line keeps to line ends without moving.
                if target == Target::Motion(Motion::LineEnd) {
                    let to_end = |caret: &Caret| Caret { column: Some(LINE_ENDS), ..*caret };
                    let all = carets.all.iter().map(to_end).collect();
                    set_carets(editor, ctx, Carets { all, primary }, Shape::Cursor);
                }
                return;
            }
            apply_operator(editor, ctx, change, taken, primary, undo_to);
            return;
        }
        ChangeKind::Insert(at) => {
            place_insert(editor, ctx, at, &cursors, primary);
            type_or_repeat(editor, ctx, change, undo_to, None);
            return;
        }
        ChangeKind::Paste { before } => {
            let Some(yanked) = read_register(ctx, change.register) else { return };
            let count = count.unwrap_or(1);
            let one_each = cursors.len() > 1 && cursors.len() == yanked.values.len();
            if yanked.blockwise && !one_each {
                let at = beside(editor, ctx, cursors[primary], before);
                let start = paste_block(editor, ctx, &yanked, count, at);
                finish_at(editor, ctx, [start], 0);
            } else {
                let cursors = paste(editor, ctx, &yanked, count, before, &cursors);
                finish_at(editor, ctx, cursors, primary);
            }
        }
        ChangeKind::Join { with_space } => {
            let lines = with_text(editor, |text| {
                let joined = |from: &usize| {
                    let (line, last) = (text.line_of(*from), text.last_line());
                    let wanted = line + count.unwrap_or(2).max(2) - 1;
                    (line < last && (wanted <= last || count.is_some_and(|count| count > 2)))
                        .then(|| (line, wanted.min(last)))
                };
                cursors.iter().filter_map(joined).collect::<Vec<_>>()
            });
            if lines.is_empty() {
                return;
            }
            join(editor, ctx, &lines, with_space, primary);
        }
        ChangeKind::ReplaceChar(ch) => {
            let count = count.unwrap_or(1);
            let edits: Vec<_> = with_text(editor, |text| {
                let edit = |from: &usize| {
                    let end = text.line_end(text.line_of(*from));
                    let mut to = *from;
                    for _ in 0..count {
                        if to >= end {
                            return None;
                        }
                        to = text.next(to);
                    }
                    Some((*from, to))
                };
                cursors.iter().filter_map(edit).collect()
            });
            if edits.is_empty() {
                return;
            }
            let ends: Vec<_> = edits.iter().map(|(_, to)| *to).collect();
            let text: Tendril = ch.to_string().repeat(count).into();
            let edits = edits.into_iter().map(|(from, to)| (from, to, Some(text.clone())));
            let ends = apply(editor, ctx, edits.collect(), &ends, Assoc::After);
            finish_at(editor, ctx, ends.into_iter().map(|end| end - 1), primary);
        }
        ChangeKind::ToggleChars => {
            let spans: Vec<_> = with_text(editor, |text| {
                let span = |from: &usize| {
                    let end = text.line_end(text.line_of(*from));
                    let mut to = *from;
                    for _ in 0..count.unwrap_or(1) {
                        to = text.next(to).min(end);
                    }
                    (*from, to)
                };
                cursors.iter().map(span).filter(|(from, to)| from < to).collect()
            });
            let ends: Vec<_> = spans.iter().map(|(_, to)| *to).collect();
            let ends = recase(editor, ctx, &spans, Case::Toggle, &ends);
            finish_at(editor, ctx, ends, primary);
        }
        ChangeKind::Add { negative } => {
            let amount = count.unwrap_or(1) as i64;
            add(editor, ctx, if negative { -amount } else { amount }, &cursors, primary);
        }
    }
    finish(editor, ctx, change, undo_to);
}

pub(crate) fn set_points(editor: &mut Editor, cursors: Vec<usize>, primary: usize) {
    let primary = primary.min(cursors.len() - 1);
    let ranges = cursors.into_iter().map(Range::point).collect();
    editor.set_selection(Selection::new(ranges, primary));
}

pub(crate) fn finish(
    editor: &Editor,
    ctx: &mut EditorCtx<'_>,
    change: Change,
    undo_to: RevisionId,
) {
    group(editor, undo_to, change.kind.is_blockwise());
    shared(ctx, |state| state.last_change = Some(change));
}

/// Makes one undo take back every revision since `undo_to`, leaving one cursor if `blockwise`.
pub(crate) fn group(editor: &Editor, undo_to: RevisionId, blockwise: bool) {
    let mut buffer = editor.document().buffer().write();
    let now = buffer.history().current_revision();
    // The buffer may have gone elsewhere in its history meanwhile, as after another window's undo.
    if now != undo_to && buffer.history().descends_from(undo_to) {
        let group = UndoGroup { from: undo_to, to: now, blockwise };
        buffer.extensions_mut().get_or_default::<UndoGroups>().record(group);
    }
}

/// Makes the last change again. A count or register typed before it replaces its own.
pub(crate) fn repeat(editor: &mut Editor, ctx: &mut EditorCtx<'_>) {
    let pending = take_pending(ctx);
    let Some(mut change) = shared(ctx, |state| state.last_change.clone()) else { return };
    change.count = pending.count.or(change.count);
    change.register = pending.register.or(change.register);
    make(editor, ctx, change);
}
