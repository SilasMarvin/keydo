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
mod tests {
    use ropey::Rope;

    use super::*;
    use crate::selection::Range;
    use crate::tui::widget::document::formatter::TextFormat;
    use crate::tui::widget::document::text_annotation::TextAnnotations;

    fn textual(
        slice: RopeSlice<'_>,
        range: Range,
        dir: Direction,
        count: usize,
        behaviour: Movement,
    ) -> Range {
        let text_fmt = TextFormat::default();
        let annotations = TextAnnotations::default();
        move_vertically(slice, range, dir, count, behaviour, &text_fmt, &annotations)
    }

    #[test]
    fn textual_clamps_cursor_to_shorter_line_but_remembers_column() {
        let rope = Rope::from("hello\nhi\nworld\n");
        let slice = rope.slice(..);

        let range = textual(slice, Range::point(3), Direction::Forward, 1, Movement::Move);
        assert_eq!(range.cursor(slice), slice.line_to_char(1) + 2);
        assert_eq!(range.old_visual_position, Some(Position::new(0, 3)));

        let range = textual(slice, range, Direction::Forward, 1, Movement::Move);
        assert_eq!(range.cursor(slice), slice.line_to_char(2) + 3);
    }

    #[test]
    fn a_count_of_zero_stays_whatever_column_is_kept() {
        let rope = Rope::from("one two three four");
        let annotations = TextAnnotations::default();
        for format in [soft_wrap_fmt(12), TextFormat::default()] {
            let kept = Some(Position::new(0, 5));
            let dir = Direction::Forward;
            let to = visual_target(rope.slice(..), 2, kept, dir, 0, &format, &annotations);
            assert_eq!((to.char_idx, to.kept.col), (2, 5));
        }
    }

    #[test]
    fn the_largest_counts_go_as_far_as_the_text_does() {
        let rope = Rope::from("one two three four\nfive six seven eight");
        let slice = rope.slice(..);
        for format in [soft_wrap_fmt(12), TextFormat::default()] {
            let to = |pos, dir, count| {
                let annotations = TextAnnotations::default();
                visual_target(slice, pos, None, dir, count, &format, &annotations)
            };
            for pos in [9, 16, 30] {
                for dir in [Direction::Forward, Direction::Backward] {
                    let end = to(pos, dir, 99);
                    assert_eq!(to(pos, dir, usize::MAX), end, "{dir:?} from {pos}");
                    assert_eq!(to(pos, dir, isize::MAX as usize), end, "{dir:?} from {pos}");
                }
            }
        }
    }

    #[test]
    fn textual_clamps_at_last_line() {
        let rope = Rope::from("one\ntwo");
        let slice = rope.slice(..);

        let range = textual(slice, Range::point(0), Direction::Forward, 10, Movement::Move);
        assert_eq!(slice.char_to_line(range.cursor(slice)), 1);
    }

    #[test]
    fn textual_preserves_sticky_column_across_lines() {
        let rope =
            Rope::from("Multiline\ntext sample\nwhich\nis merely alphabetic\nand whitespaced\n");
        let slice = rope.slice(..);

        let mut range = Range::point(slice.line_to_char(0) + 8);

        range = textual(slice, range, Direction::Forward, 1, Movement::Move);
        assert_eq!(range.cursor(slice), slice.line_to_char(1) + 8);

        range = textual(slice, range, Direction::Forward, 1, Movement::Move);
        assert_eq!(range.cursor(slice), slice.line_to_char(2) + 5);
        assert_eq!(range.old_visual_position, Some(Position::new(0, 8)));

        range = textual(slice, range, Direction::Forward, 1, Movement::Move);
        assert_eq!(range.cursor(slice), slice.line_to_char(3) + 8);

        range = textual(slice, range, Direction::Backward, 999, Movement::Move);
        assert_eq!(range.cursor(slice), slice.line_to_char(0) + 8);
    }

    #[test]
    fn textual_uses_current_column_after_horizontal_jump() {
        let rope = Rope::from("hello\nhi\nworld\n");
        let slice = rope.slice(..);

        let mut range = textual(slice, Range::point(4), Direction::Forward, 1, Movement::Move);
        range = textual(slice, range, Direction::Forward, 1, Movement::Move);
        assert_eq!(range.old_visual_position, Some(Position::new(0, 4)));

        range = range.put_cursor(slice, range.cursor(slice) - 1, false);
        assert_eq!(range.old_visual_position, None);

        range = textual(slice, range, Direction::Forward, 1, Movement::Move);
        assert_eq!(range.cursor(slice), slice.line_to_char(3));
        assert_eq!(range.old_visual_position, Some(Position::new(0, 3)));
    }

    #[test]
    fn textual_extend_records_sticky_column() {
        let rope = Rope::from("hello\nhi\nworld\n");
        let slice = rope.slice(..);

        let range = textual(
            slice,
            Range::new(slice.line_to_char(0) + 4, slice.line_to_char(0) + 4),
            Direction::Forward,
            1,
            Movement::Extend,
        );
        assert_eq!(range.anchor, slice.line_to_char(0) + 4);
        assert_eq!(range.cursor(slice), slice.line_to_char(1) + 2);
        assert_eq!(range.old_visual_position, Some(Position::new(0, 4)));
    }

    #[test]
    fn visual_collapses_to_textual_when_soft_wrap_disabled() {
        let rope = Rope::from("hello\nhi\nworld\n");
        let slice = rope.slice(..);
        let text_fmt = TextFormat::default();
        assert!(!text_fmt.soft_wrap);

        let a_annot = TextAnnotations::default();
        let b_annot = TextAnnotations::default();
        let range = Range::point(4);
        let lhs = move_vertically(
            slice,
            range,
            Direction::Forward,
            1,
            Movement::Move,
            &text_fmt,
            &a_annot,
        );
        let rhs = move_vertically_visual(
            slice,
            range,
            Direction::Forward,
            1,
            Movement::Move,
            &text_fmt,
            &b_annot,
        );
        assert_eq!(lhs, rhs);
    }

    fn soft_wrap_fmt(width: u16) -> TextFormat {
        TextFormat {
            soft_wrap: true,
            viewport_width: width,
            wrap_indicator: Box::from("-> "),
            ..TextFormat::default()
        }
    }

    #[test]
    fn visual_within_wrapped_line() {
        let rope = Rope::from("abcdefghijklmnopqrstuvwxyz");
        let slice = rope.slice(..);
        let text_fmt = soft_wrap_fmt(12);
        assert!(text_fmt.soft_wrap);

        let mut range = Range::point(13);
        let annot = TextAnnotations::default();
        range = move_vertically_visual(
            slice,
            range,
            Direction::Forward,
            1,
            Movement::Move,
            &text_fmt,
            &annot,
        );
        assert_eq!(range.cursor(slice), 22);
        assert_eq!(range.old_visual_position, Some(Position::new(0, 4)));
    }

    #[test]
    fn visual_crosses_line_boundary() {
        let rope = Rope::from("abcdefghijklmnopqrstuvwxyz\nbcde\n");
        let slice = rope.slice(..);
        let text_fmt = soft_wrap_fmt(12);

        let mut range = Range::point(25);
        let annot = TextAnnotations::default();
        range = move_vertically_visual(
            slice,
            range,
            Direction::Forward,
            1,
            Movement::Move,
            &text_fmt,
            &annot,
        );
        assert_eq!(range.cursor(slice), 31);
    }

    #[test]
    fn visual_backward_within_wrapped_line() {
        let rope = Rope::from("abcdefghijklmnopqrstuvwxyz");
        let slice = rope.slice(..);
        let text_fmt = soft_wrap_fmt(12);

        let mut range = Range::point(25);
        let annot = TextAnnotations::default();
        range = move_vertically_visual(
            slice,
            range,
            Direction::Backward,
            1,
            Movement::Move,
            &text_fmt,
            &annot,
        );
        assert_eq!(range.cursor(slice), 16);
    }

    #[test]
    fn a_target_carries_on_at_the_place_kept() {
        let rope = Rope::from("abcdefghijklmnopqrstuvwxyz\nbc\nabcdef\n");
        let slice = rope.slice(..);
        let target = |text_fmt: &TextFormat, pos, kept, dir, count| {
            let annotations = TextAnnotations::default();
            visual_target(slice, pos, kept, dir, count, text_fmt, &annotations)
        };

        let plain = TextFormat::default();
        let first = target(&plain, 4, None, Direction::Forward, 1);
        assert_eq!((first.char_idx, first.kept), (29, Position::new(0, 4)));
        let second = target(&plain, first.char_idx, Some(first.kept), Direction::Forward, 1);
        assert_eq!((second.char_idx, second.kept), (34, Position::new(0, 4)));
        let anew = target(&plain, first.char_idx, None, Direction::Forward, 1);
        assert_eq!((anew.char_idx, anew.kept), (32, Position::new(0, 2)));

        let annotations = TextAnnotations::default();
        let (format, down) = (soft_wrap_fmt(12), Direction::Forward);
        let line = textual_target(slice, 4, None, down, 1, &format, &annotations);
        assert_eq!((line.char_idx, line.kept), (29, Position::new(0, 4)), "over every row of it");

        // The first row holds twelve characters, and the indicator opens the next.
        let wrapped = target(&soft_wrap_fmt(12), 4, None, Direction::Forward, 1);
        assert_eq!((wrapped.char_idx, wrapped.kept), (13, Position::new(0, 4)));
    }
}
