//! Changing blocks of text. Typing goes to every line of the block at once, with a cursor on
//! each, and leaves one cursor behind.

use keydo_core::graphemes::grapheme_width;
use keydo_core::history::RevisionId;
use keydo_core::line_ending::LineEnding;
use keydo_core::transaction::Assoc;
use keydo_core::tui::widget::editor::Editor;

use crate::block::Block;
use crate::block::BlockSize;
use crate::block::at_column;
use crate::block::column_of;
use crate::block::width_at;
use crate::carets::Carets;
use crate::carets::tab_width;
use crate::carets::with_text;
use crate::change::Change;
use crate::change::ChangeKind;
use crate::edit::Edit;
use crate::edit::apply;
use crate::edit::finish;
use crate::edit::operate::Taken;
use crate::edit::operate::apply_operator;
use crate::edit::operate::clear;
use crate::edit::registers::store;
use crate::edit::session::type_or_repeat;
use crate::edit::set_points;
use crate::engine::EditorCtx;
use crate::engine::finish_at;
use crate::engine::revision;
use crate::engine::take_pending;
use crate::object::Span;
use crate::operator::Operator;
use crate::register::Yanked;
use crate::visual::remember_visual;

/// The block selected, in visual block mode.
pub(crate) fn selected_block(editor: &Editor, ctx: &EditorCtx<'_>, carets: &Carets) -> Block {
    let tab_width = tab_width(editor, ctx);
    with_text(editor, |text| Block::of(text, carets.all[carets.primary], tab_width))
}

pub(crate) fn sized_block(
    editor: &Editor,
    ctx: &EditorCtx<'_>,
    from: usize,
    size: BlockSize,
) -> Block {
    let tab_width = tab_width(editor, ctx);
    with_text(editor, |text| Block::sized(text, from, size, tab_width))
}

/// The text of a block, line by line. A line that ends before it gives its end.
pub(crate) fn taken(editor: &Editor, ctx: &EditorCtx<'_>, block: Block) -> Vec<Taken> {
    let tab_width = tab_width(editor, ctx);
    with_text(editor, |text| {
        let lines = block.first..=block.last;
        let right = block.right.unwrap_or_else(|| {
            let ends = lines.clone().map(|line| column_of(text, text.line_end(line), tab_width));
            // The widest line's end counts as one of its columns.
            ends.max().unwrap_or(block.left) + 1
        });
        let taken = |line| {
            let on_line = block.on_line(text, line);
            let end = text.line_end(line);
            let missing = if on_line.is_none() { right - block.left } else { 0 };
            let (start, end) = on_line.unwrap_or((end, end));
            let span = Span { start, end, linewise: false };
            let column = Some(column_of(text, start, tab_width));
            Taken { span, cursor: start, column, missing }
        };
        lines.map(taken).collect()
    })
}

/// Leaves one cursor, at `home` or else where the first one is.
pub(crate) fn collapse(editor: &mut Editor, home: Option<usize>) {
    let at = home.unwrap_or_else(|| editor.document().selection().ranges()[0].from());
    let at = with_text(editor, |text| text.on_char(at));
    set_points(editor, vec![at], 0);
}

pub(crate) fn operate_on_block(
    editor: &mut Editor,
    ctx: &mut EditorCtx<'_>,
    change: Change,
    block: Block,
    undo_to: RevisionId,
) {
    let ChangeKind::Operate { operator, target } = change.kind else { return };
    if matches!(operator, Operator::Indent | Operator::Unindent) {
        shift(editor, ctx, &change, operator, block);
        collapse(editor, None);
        finish(editor, ctx, change, undo_to);
        return;
    }
    let mut taken = taken(editor, ctx, block);
    if operator == Operator::Change {
        let is_empty = editor.document().buffer().read().rope().len_bytes() == 0;
        if !is_empty {
            store(editor, ctx, change.register, &taken, Some(target), true);
        }
        // Lines that end before the block are typed on no more than they are deleted from.
        taken.retain(|taken| taken.missing == 0);
        clear(editor, ctx, &taken, 0);
        type_or_repeat(editor, ctx, change, undo_to, None);
        return;
    }
    apply_operator(editor, ctx, change, taken, 0, undo_to);
    collapse(editor, None);
}

/// Moves the text from the block's first column on by levels of indentation.
fn shift(
    editor: &mut Editor,
    ctx: &mut EditorCtx<'_>,
    change: &Change,
    operator: Operator,
    block: Block,
) {
    let levels = change.count.unwrap_or(1);
    let tab_width = tab_width(editor, ctx);
    let (level, columns) = {
        let buffer = editor.document().buffer().read();
        let indentation = buffer.indentation(&ctx.config().editor);
        (indentation.unit(), usize::from(indentation.level_width().get()))
    };
    let (edits, starts) = with_text(editor, |text| {
        let lines = (block.first..=block.last).filter_map(|line| block.on_line(text, line));
        let edit = |(start, _)| {
            if operator == Operator::Indent {
                return (start, start, Some(level.repeat(levels).into()));
            }
            let (mut end, mut column) = (start, column_of(text, start, tab_width));
            let until = column + levels * columns;
            while column < until && text.char(end).is_some_and(char::is_whitespace) {
                column += width_at(text, end, column, tab_width);
                end = text.next(end);
            }
            (start, end, None)
        };
        let edits: Vec<Edit> = lines.map(edit).collect();
        let starts: Vec<_> = edits.iter().map(|(start, ..)| *start).collect();
        (edits, starts)
    });
    let starts = apply(editor, ctx, edits, &starts, Assoc::Before);
    finish_at(editor, ctx, starts, 0);
}

/// `I` and `A` over a visual block.
pub(crate) fn insert_at_selection(editor: &mut Editor, ctx: &mut EditorCtx<'_>, append: bool) {
    let undo_to = revision(editor);
    let pending = take_pending(ctx);
    let carets = remember_visual(editor, ctx);
    let block = selected_block(editor, ctx, &carets);
    let kind = ChangeKind::InsertBlock { size: block.size(), append };
    let change = Change { kind, count: pending.count, register: None, typed: None };
    insert(editor, ctx, change, block, append, undo_to);
}

/// Starts typing before a block, or after it, where lines too short for it are made longer.
pub(crate) fn insert(
    editor: &mut Editor,
    ctx: &mut EditorCtx<'_>,
    change: Change,
    block: Block,
    append: bool,
    undo_to: RevisionId,
) {
    let tab_width = tab_width(editor, ctx);
    let (edits, at, home) = with_text(editor, |text| {
        let (mut edits, mut at): (Vec<Edit>, Vec<usize>) = Default::default();
        for line in block.first..=block.last {
            if !append {
                at.extend(block.on_line(text, line).map(|(start, _)| start));
                continue;
            }
            let Some(right) = block.right else {
                at.push(text.line_end(line));
                continue;
            };
            let (pos, column) = at_column(text, line, right, tab_width);
            at.push(pos);
            if column < right {
                edits.push((pos, pos, Some(" ".repeat(right - column).into())));
            }
        }
        (edits, at, at_column(text, block.first, block.left, tab_width).0)
    });
    if at.is_empty() {
        return;
    }
    let at = apply(editor, ctx, edits, &at, Assoc::After);
    set_points(editor, at, 0);
    type_or_repeat(editor, ctx, change, undo_to, Some(home));
}

/// Where to paste a block at a cursor: its line, and the column before or after it.
pub(crate) fn beside(
    editor: &Editor,
    ctx: &EditorCtx<'_>,
    cursor: usize,
    before: bool,
) -> (usize, usize) {
    let tab_width = tab_width(editor, ctx);
    with_text(editor, |text| {
        let column = column_of(text, cursor, tab_width);
        let after = !before && !text.is_line_end(cursor);
        let width = if after { width_at(text, cursor, column, tab_width) } else { 0 };
        (text.line_of(cursor), column + width)
    })
}

/// Inserts a block's lines at `column` of `line` and those below, adding lines when there are too
/// few, and gives where its first corner is.
pub(crate) fn paste_block(
    editor: &mut Editor,
    ctx: &EditorCtx<'_>,
    yanked: &Yanked,
    count: usize,
    (line, column): (usize, usize),
) -> usize {
    let tab_width = tab_width(editor, ctx);
    let ending: LineEnding = editor.document().buffer().read().line_ending();
    let ending = ending.as_str();
    let width = |value: &str| {
        value.chars().map(|ch| grapheme_width(ch.encode_utf8(&mut [0; 4]))).sum::<usize>()
    };
    let widest = yanked.values.iter().map(|value| width(value)).max().unwrap_or(0);
    let (edits, start) = with_text(editor, |text| {
        let mut edits: Vec<Edit> = Vec::new();
        let mut below = String::new();
        let last = text.last_line();
        let ends_in_terminator = text.next_line_start(last) > text.line_end(last);
        let start = at_column(text, line, column, tab_width).0;
        for (row, value) in yanked.values.iter().enumerate() {
            let line = line + row;
            let (at, reached, at_end) = if line <= last {
                let (at, reached) = at_column(text, line, column, tab_width);
                (at, reached, text.is_line_end(at))
            } else {
                (text.len(), 0, true)
            };
            let fill = " ".repeat(widest - width(value));
            let filled = format!("{value}{fill}").repeat(count);
            let pasted = if at_end { &filled[..filled.len() - fill.len()] } else { &filled };
            let padded = format!("{}{pasted}", " ".repeat(column.saturating_sub(reached)));
            if line <= last {
                edits.push((at, at, Some(padded.into())));
            } else if ends_in_terminator {
                below.extend([padded.as_str(), ending]);
            } else {
                below.extend([ending, padded.as_str()]);
            }
        }
        if !below.is_empty() {
            edits.push((text.len(), text.len(), Some(below.into())));
        }
        (edits, start)
    });
    apply(editor, ctx, edits, &[start], Assoc::Before)[0]
}
