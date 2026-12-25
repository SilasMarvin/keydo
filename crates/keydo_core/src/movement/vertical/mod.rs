//! Vertical cursor motion.

use ropey::RopeSlice;

use crate::graphemes::prev_grapheme_boundary;
use crate::movement::Direction;
use crate::movement::Movement;
use crate::position::Position;
use crate::position::char_idx_at_visual_block_offset;
use crate::position::char_idx_at_visual_text_offset;
use crate::position::visual_offset_from_block;
use crate::selection::Range;
use crate::tui::widget::document::formatter::TextFormat;
use crate::tui::widget::document::text_annotation::TextAnnotations;

/// Move by logical lines, preserving the sticky visual column.
#[allow(clippy::too_many_arguments)]
pub fn move_vertically(
    slice: RopeSlice,
    range: Range,
    dir: Direction,
    count: usize,
    behaviour: Movement,
    text_fmt: &TextFormat,
    annotations: &TextAnnotations,
) -> Range {
    if count == 0 {
        return range;
    }

    let (pos, kept) = (range.cursor(slice), range.old_visual_position);
    let target = textual_target(slice, pos, kept, dir, count, text_fmt, annotations);
    finish(slice, range, behaviour, target)
}

/// Where moving by row ends up. What [`textual_target`] and [`visual_target`] find.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct VerticalTarget {
    /// The char index there.
    pub char_idx: usize,
    /// The place in its line the motion keeps to across shorter ones, for the range's
    /// [`old_visual_position`](Range::old_visual_position).
    pub kept: Position,
}

/// Where `count` logical lines from `pos` is, for a cursor of any kind: on a character or between
/// two. `kept` is the place kept to by the motion before, when this one carries on from it.
#[allow(clippy::too_many_arguments)]
pub fn textual_target(
    slice: RopeSlice,
    pos: usize,
    kept: Option<Position>,
    dir: Direction,
    count: usize,
    text_fmt: &TextFormat,
    annotations: &TextAnnotations,
) -> VerticalTarget {
    let line_idx = slice.char_to_line(pos);
    let line_start = slice.line_to_char(line_idx);
    let mut visual_pos = visual_offset_from_block(slice, line_start, pos, text_fmt, annotations).0;
    // Rows of inline text alone can open a line. They are no part of it, so the row kept across
    // lines counts from the line's own first row.
    visual_pos.row -= first_text_row(slice, line_start, text_fmt, annotations);

    let mut sticky = kept.unwrap_or(visual_pos);
    sticky.row = sticky.row.max(visual_pos.row);

    let new_pos = match count {
        0 => pos,
        _ => jump_textual(slice, line_idx, dir, count, sticky, text_fmt, annotations),
    };
    VerticalTarget { char_idx: new_pos, kept: sticky }
}

/// Move by visual rows, preserving the sticky visual column.
#[allow(clippy::too_many_arguments)]
pub fn move_vertically_visual(
    slice: RopeSlice,
    range: Range,
    dir: Direction,
    count: usize,
    behaviour: Movement,
    text_fmt: &TextFormat,
    annotations: &TextAnnotations,
) -> Range {
    if !text_fmt.soft_wrap {
        return move_vertically(slice, range, dir, count, behaviour, text_fmt, annotations);
    }
    if count == 0 {
        return range;
    }

    let (pos, kept) = (range.cursor(slice), range.old_visual_position);
    let target = visual_target(slice, pos, kept, dir, count, text_fmt, annotations);
    finish(slice, range, behaviour, target)
}

/// [`textual_target`], counting the rows soft wrap draws.
#[allow(clippy::too_many_arguments)]
pub fn visual_target(
    slice: RopeSlice,
    pos: usize,
    kept: Option<Position>,
    dir: Direction,
    count: usize,
    text_fmt: &TextFormat,
    annotations: &TextAnnotations,
) -> VerticalTarget {
    if !text_fmt.soft_wrap {
        return textual_target(slice, pos, kept, dir, count, text_fmt, annotations);
    }
    let line_start = slice.line_to_char(slice.char_to_line(pos));
    let visual_pos = visual_offset_from_block(slice, line_start, pos, text_fmt, annotations).0;

    let sticky_col = kept.map_or(visual_pos.col, |p| p.col);
    let new_pos = match count {
        0 => pos,
        _ => jump_visual(slice, pos, dir, count, sticky_col, text_fmt, annotations),
    };
    VerticalTarget { char_idx: new_pos, kept: Position::new(0, sticky_col) }
}

/// Jump `count` visual rows from the row `pos` is drawn on.
fn jump_visual(
    slice: RopeSlice,
    pos: usize,
    dir: Direction,
    count: usize,
    sticky_col: usize,
    text_fmt: &TextFormat,
    annotations: &TextAnnotations,
) -> usize {
    // More rows than any text has, with room to add to without overflow.
    let count = count.min(usize::MAX / 4) as isize;
    let row_off = match dir {
        Direction::Forward => count,
        Direction::Backward => -count,
    };
    char_idx_at_visual_text_offset(slice, pos, row_off, sticky_col, text_fmt, annotations, dir)
}

/// Jump by logical lines at the stored visual position.
fn jump_textual(
    slice: RopeSlice,
    line_idx: usize,
    dir: Direction,
    count: usize,
    sticky: Position,
    text_fmt: &TextFormat,
    annotations: &TextAnnotations,
) -> usize {
    let mut new_line_idx = match dir {
        Direction::Forward => line_idx.saturating_add(count),
        Direction::Backward => line_idx.saturating_sub(count),
    };

    let line = if new_line_idx >= slice.len_lines() - 1 {
        new_line_idx = slice.len_lines() - 1;
        slice
    } else {
        // Exclude the terminator so the search stays on the target line.
        let new_line_end = prev_grapheme_boundary(slice, slice.line_to_char(new_line_idx + 1));
        slice.slice(..new_line_end)
    };

    let new_line_start = line.line_to_char(new_line_idx);
    let row = sticky.row + first_text_row(line, new_line_start, text_fmt, annotations);
    char_idx_at_visual_block_offset(line, new_line_start, row, sticky.col, text_fmt, annotations).0
}

/// The row a line's first character is drawn on, below any rows of inline text that open it.
fn first_text_row(
    slice: RopeSlice,
    line_start: usize,
    text_fmt: &TextFormat,
    annotations: &TextAnnotations,
) -> usize {
    visual_offset_from_block(slice, line_start, line_start, text_fmt, annotations).0.row
}

/// Move the cursor and persist the sticky column.
fn finish(slice: RopeSlice, range: Range, behaviour: Movement, target: VerticalTarget) -> Range {
    let new_pos = target.char_idx;
    if behaviour == Movement::Extend && slice.line(slice.char_to_line(new_pos)).len_chars() == 0 {
        return range;
    }
    let mut result = range.put_cursor(slice, new_pos, behaviour == Movement::Extend);
    result.old_visual_position = Some(target.kept);
    result
}

#[cfg(test)]
mod tests;
