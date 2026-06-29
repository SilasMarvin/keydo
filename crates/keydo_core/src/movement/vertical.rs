//! Pure vertical-cursor motion: jump the cursor up/down by logical or
//! visual lines while preserving the visual column across shorter target
//! lines (the "sticky column" behavior ported from helix-core).
//!
//! The sticky column lives on [`Range::old_visual_position`]; every vertical
//! jump writes it and every non-vertical cursor move clears it. See
//! [`crate::selection::Range::old_visual_position`] for the full lifecycle.

use ropey::RopeSlice;

use crate::graphemes::prev_grapheme_boundary;
use crate::movement::Direction;
use crate::movement::Movement;
use crate::position::Position;
use crate::position::char_idx_at_visual_block_offset;
use crate::position::char_idx_at_visual_offset;
use crate::position::visual_offset_from_block;
use crate::selection::Range;
use crate::tui::widget::document::formatter::TextFormat;
use crate::tui::widget::document::text_annotation::TextAnnotations;

/// Which line-spacing [`move_vertically`] honors.
///
/// `Textual` jumps `count` *logical* lines regardless of soft-wrap; `Visual`
/// jumps `count` *visual* rows so soft-wrapped continuations count as
/// separate rows. With soft-wrap off the two modes produce identical
/// results, so `Visual` mode transparently downgrades to `Textual`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VerticalMode {
    /// Jump by logical lines (`gj`/`gk` in helix).
    Textual,
    /// Jump by visual rows, honoring soft-wrap (`j`/`k` in helix).
    Visual,
}

/// Move the cursor `count` lines up or down, in the direction of `dir`.
///
/// Writes the requested visual column to [`Range::old_visual_position`]
/// after every jump so the next vertical jump restores the visual column on
/// a wider target line. The cursor clamps to the target line's last grapheme
/// when the line is shorter than the requested column, but the requested
/// column itself survives.
///
/// `mode` selects text-line (`gj`/`gk`) vs visual-line (`j`/`k`) counting.
/// With soft-wrap disabled the two modes are identical.
#[allow(clippy::too_many_arguments)]
pub fn move_vertically(
    slice: RopeSlice,
    range: Range,
    dir: Direction,
    count: usize,
    behaviour: Movement,
    text_fmt: &TextFormat,
    annotations: &mut TextAnnotations,
    mode: VerticalMode,
) -> Range {
    if count == 0 {
        return range;
    }
    // Drop virtual lines so the formatter doesn't strand the cursor on a
    // row that doesn't exist in the buffer.
    annotations.clear_line_annotations();

    let pos = range.cursor(slice);
    let line_idx = slice.char_to_line(pos);
    let line_start = slice.line_to_char(line_idx);
    let visual_pos = visual_offset_from_block(slice, line_start, pos, text_fmt, annotations).0;

    let mut sticky = range.old_visual_position.unwrap_or(visual_pos);
    sticky.row = sticky.row.max(visual_pos.row);

    // Visual mode with soft-wrap off collapses to logical-line motion.
    let (new_pos, sticky_out) = match mode {
        VerticalMode::Textual => {
            jump_textual(slice, line_idx, dir, count, sticky, text_fmt, annotations)
        }
        VerticalMode::Visual if text_fmt.soft_wrap => jump_visual(
            slice,
            line_start,
            visual_pos,
            dir,
            count,
            sticky.col,
            text_fmt,
            annotations,
        ),
        VerticalMode::Visual => {
            jump_textual(slice, line_idx, dir, count, sticky, text_fmt, annotations)
        }
    };

    // Extending the selection past the end of a blank line is a no-op so
    // the anchor doesn't get dragged through line endings.
    if behaviour == Movement::Extend && slice.line(slice.char_to_line(new_pos)).len_chars() == 0 {
        return range;
    }

    let mut result = range.put_cursor(slice, new_pos, behaviour == Movement::Extend);
    result.old_visual_position = Some(sticky_out);
    result
}

/// Jump `count` logical lines in `dir` from `line_idx`, using the sticky
/// `(row, col)` to land at the same column on the new line (clamped on
/// shorter targets).
fn jump_textual(
    slice: RopeSlice,
    line_idx: usize,
    dir: Direction,
    count: usize,
    sticky: Position,
    text_fmt: &TextFormat,
    annotations: &mut TextAnnotations,
) -> (usize, Position) {
    let mut new_line_idx = match dir {
        Direction::Forward => line_idx.saturating_add(count),
        Direction::Backward => line_idx.saturating_sub(count),
    };

    // Trim the target line's terminator so the visual-row search doesn't
    // spill onto the next block on the last line.
    let line = if new_line_idx >= slice.len_lines() - 1 {
        new_line_idx = slice.len_lines() - 1;
        slice
    } else {
        let new_line_end = prev_grapheme_boundary(slice, slice.line_to_char(new_line_idx + 1));
        slice.slice(..new_line_end)
    };

    let new_line_start = line.line_to_char(new_line_idx);
    let (new_pos, _) = char_idx_at_visual_block_offset(
        line,
        new_line_start,
        sticky.row,
        sticky.col,
        text_fmt,
        annotations,
    );
    (new_pos, sticky)
}

/// Jump `count` visual rows in `dir` from the cursor's current visual row.
/// Soft-wrap-aware; callers with soft-wrap disabled should use `Textual`.
///
/// The trick: `char_idx_at_visual_offset` measures the target row from its
/// anchor's *block*, not from the anchor itself. Anchoring at `block_off`
/// (the start of the block containing the cursor) means the helper's
/// block-relative adjustment is `(0, 0)` and the absolute row
/// `visual_pos.row + count` (forward) or `visual_pos.row - count`
/// (backward) lands at the right spot.
#[allow(clippy::too_many_arguments)]
fn jump_visual(
    slice: RopeSlice,
    block_off: usize,
    visual_pos: Position,
    dir: Direction,
    count: usize,
    sticky_col: usize,
    text_fmt: &TextFormat,
    annotations: &mut TextAnnotations,
) -> (usize, Position) {
    let row_off = match dir {
        Direction::Forward => visual_pos.row as isize + count as isize,
        Direction::Backward => visual_pos.row as isize - count as isize,
    };
    let (mut new_pos, virtual_rows) =
        char_idx_at_visual_offset(slice, block_off, row_off, sticky_col, text_fmt, annotations);
    // Step over virtual rows so a forward jump lands on the next real text
    // line instead of the empty row above it. Backward has nothing to step
    // over: the helper already walks into the previous block if needed.
    if dir == Direction::Forward {
        new_pos += (virtual_rows != 0) as usize;
    }
    // Visual mode's row slot is unused on the next call (the helper reads
    // the absolute row from the cursor), so reset it to 0 to keep the
    // cached state self-explanatory.
    (new_pos, Position::new(0, sticky_col))
}

#[cfg(test)]
mod tests {
    use ropey::Rope;

    use super::*;
    use crate::selection::Range;
    use crate::tui::widget::document::formatter::TextFormat;
    use crate::tui::widget::document::text_annotation::TextAnnotations;

    /// Run `move_vertically` with the default formatter/annotations so the
    /// tests stay focused on the motion logic, not the boilerplate.
    fn vert(
        slice: RopeSlice<'_>,
        range: Range,
        dir: Direction,
        count: usize,
        behaviour: Movement,
        mode: VerticalMode,
    ) -> Range {
        let text_fmt = TextFormat::default();
        let mut annotations = TextAnnotations::default();
        move_vertically(slice, range, dir, count, behaviour, &text_fmt, &mut annotations, mode)
    }

    #[test]
    fn textual_clamps_cursor_to_shorter_line_but_remembers_column() {
        let rope = Rope::from("hello\nhi\nworld\n");
        let slice = rope.slice(..);

        // Start on the second 'l' (col 3) of "hello".
        let range = vert(
            slice,
            Range::point(3),
            Direction::Forward,
            1,
            Movement::Move,
            VerticalMode::Textual,
        );
        // The cursor clamps to the end of the shorter "hi", but the stored
        // sticky column survives — the next jump to a wider line restores it.
        assert_eq!(range.cursor(slice), slice.line_to_char(1) + 2);
        assert_eq!(range.old_visual_position, Some(Position::new(0, 3)));

        let range =
            vert(slice, range, Direction::Forward, 1, Movement::Move, VerticalMode::Textual);
        // "world" is wider: column 3 restored.
        assert_eq!(range.cursor(slice), slice.line_to_char(2) + 3);
    }

    #[test]
    fn textual_clamps_at_last_line() {
        let rope = Rope::from("one\ntwo");
        let slice = rope.slice(..);

        let range = vert(
            slice,
            Range::point(0),
            Direction::Forward,
            10,
            Movement::Move,
            VerticalMode::Textual,
        );
        assert_eq!(slice.char_to_line(range.cursor(slice)), 1);
    }

    /// Helix's `vertical_moves_jumping_column` test, ported: a wider → shorter →
    /// wider column-preserving round trip.
    #[test]
    fn textual_preserves_sticky_column_across_lines() {
        let rope =
            Rope::from("Multiline\ntext sample\nwhich\nis merely alphabetic\nand whitespaced\n");
        let slice = rope.slice(..);

        // Cursor at (line 0, col 8) — end of "Multiline".
        let mut range = Range::point(slice.line_to_char(0) + 8);

        // Down 1: "text sample" is wider → col 8 preserved.
        range = vert(slice, range, Direction::Forward, 1, Movement::Move, VerticalMode::Textual);
        assert_eq!(range.cursor(slice), slice.line_to_char(1) + 8);

        // Down 1: "which" is shorter → clamp to col 5, sticky col still 8.
        range = vert(slice, range, Direction::Forward, 1, Movement::Move, VerticalMode::Textual);
        assert_eq!(range.cursor(slice), slice.line_to_char(2) + 5);
        assert_eq!(range.old_visual_position, Some(Position::new(0, 8)));

        // Down 1: "is merely alphabetic" is wider → col 8 restored.
        range = vert(slice, range, Direction::Forward, 1, Movement::Move, VerticalMode::Textual);
        assert_eq!(range.cursor(slice), slice.line_to_char(3) + 8);

        // Big jump up restores col 8 at the start.
        range = vert(slice, range, Direction::Backward, 999, Movement::Move, VerticalMode::Textual);
        assert_eq!(range.cursor(slice), slice.line_to_char(0) + 8);
    }

    /// A horizontal jump clears `old_visual_position` (via `put_cursor`'s
    /// `Range::new`/`Range::point`) so the next vertical motion starts fresh
    /// from the cursor's new column.
    #[test]
    fn textual_uses_current_column_after_horizontal_jump() {
        let rope = Rope::from("hello\nhi\nworld\n");
        let slice = rope.slice(..);

        // Park at line 0, col 4, then jump down to build up a sticky col.
        let mut range = vert(
            slice,
            Range::point(4),
            Direction::Forward,
            1,
            Movement::Move,
            VerticalMode::Textual,
        );
        range = vert(slice, range, Direction::Forward, 1, Movement::Move, VerticalMode::Textual);
        assert_eq!(range.old_visual_position, Some(Position::new(0, 4)));

        // Horizontal jump clears the sticky col (put_cursor → Range::point).
        range = crate::movement::move_horizontally(
            slice,
            range,
            Direction::Backward,
            1,
            Movement::Move,
        );
        assert_eq!(range.old_visual_position, None);

        // Next vertical jump snaps to the new cursor col on the target line.
        // The cursor is now at line 2 col 3 ('l' of "world"); the visual
        // column is 3, and that becomes the requested sticky col for the
        // next jump. The cursor itself clamps to col 0 on the empty line 3.
        range = vert(slice, range, Direction::Forward, 1, Movement::Move, VerticalMode::Textual);
        assert_eq!(range.cursor(slice), slice.line_to_char(3));
        assert_eq!(range.old_visual_position, Some(Position::new(0, 3)));
    }

    /// Extend keeps the anchor and still stores the sticky column for the next jump.
    #[test]
    fn textual_extend_records_sticky_column() {
        let rope = Rope::from("hello\nhi\nworld\n");
        let slice = rope.slice(..);

        // Cursor on 'o' of "hello" with extend behavior so anchor stays put.
        let range = vert(
            slice,
            Range::new(slice.line_to_char(0) + 4, slice.line_to_char(0) + 4),
            Direction::Forward,
            1,
            Movement::Extend,
            VerticalMode::Textual,
        );
        // Anchor preserved at the original column.
        assert_eq!(range.anchor, slice.line_to_char(0) + 4);
        // Cursor clamps to the end of the shorter "hi".
        assert_eq!(range.cursor(slice), slice.line_to_char(1) + 2);
        // Sticky column tracks the *requested* column (4), not the clamped one
        // (2) — the next jump restores it when the target line is wider.
        assert_eq!(range.old_visual_position, Some(Position::new(0, 4)));
    }

    /// With soft-wrap off, `Visual` mode produces identical results to
    /// `Textual` mode (visual rows and logical lines coincide).
    #[test]
    fn visual_collapses_to_textual_when_soft_wrap_disabled() {
        let rope = Rope::from("hello\nhi\nworld\n");
        let slice = rope.slice(..);
        let text_fmt = TextFormat::default();
        assert!(!text_fmt.soft_wrap);

        let mut a_annot = TextAnnotations::default();
        let mut b_annot = TextAnnotations::default();
        let range = Range::point(4);
        let lhs = move_vertically(
            slice,
            range,
            Direction::Forward,
            1,
            Movement::Move,
            &text_fmt,
            &mut a_annot,
            VerticalMode::Textual,
        );
        let rhs = move_vertically(
            slice,
            range,
            Direction::Forward,
            1,
            Movement::Move,
            &text_fmt,
            &mut b_annot,
            VerticalMode::Visual,
        );
        assert_eq!(lhs, rhs);
    }

    /// Build a TextFormat with soft-wrap forced on at a given viewport width,
    /// using the default `wrap_indicator = " "` (one space).
    fn soft_wrap_fmt(width: u16) -> TextFormat {
        TextFormat { soft_wrap: true, viewport_width: width, ..TextFormat::default() }
    }

    /// Cursor at a wrapped visual row moves down one visual row at the same
    /// column when the next row sits inside the same logical line. The default
    /// wrap_indicator (`" "`) takes col 0 of each wrapped row, so chars start
    /// at col 1 — this test pins that accounting.
    #[test]
    fn visual_within_wrapped_line() {
        // 26 letters, viewport 12, default wrap_indicator " ". Visual layout:
        //   row 0: "abcdefghijkl"      (cols 0-11, 12 chars)
        //   row 1: " mnopqrstuvw"      (col 0 = wrap_ind, cols 1-11 = 11 chars)
        //   row 2: " xyz"              (col 0 = wrap_ind, cols 1-3  = 3 chars)
        // Cursor at 'n' (char 13, row 1 col 2). Forward 1 → row 2 col 2 = 'y'
        // (char 24). Sticky col resets to 2.
        let rope = Rope::from("abcdefghijklmnopqrstuvwxyz");
        let slice = rope.slice(..);
        let text_fmt = soft_wrap_fmt(12);
        assert!(text_fmt.soft_wrap);

        let mut range = Range::point(13);
        let mut annot = TextAnnotations::default();
        range = move_vertically(
            slice,
            range,
            Direction::Forward,
            1,
            Movement::Move,
            &text_fmt,
            &mut annot,
            VerticalMode::Visual,
        );
        assert_eq!(range.cursor(slice), 24);
        assert_eq!(range.old_visual_position, Some(Position::new(0, 2)));
    }

    /// Cursor on the last wrapped row of a logical line drops to the same
    /// visual column on the next line.
    #[test]
    fn visual_crosses_line_boundary() {
        // Line 0 = "abcdefghijklmnopqrstuvwxyz" wraps to rows 0,1,2 (with
        // wrap_ind at col 0 of each). Line 1 = "bcde\n" is short and fits on
        // row 3 starting at col 0 (no wrap_ind at line starts).
        let rope = Rope::from("abcdefghijklmnopqrstuvwxyz\nbcde\n");
        let slice = rope.slice(..);
        let text_fmt = soft_wrap_fmt(12);

        // Cursor at 'z' (char 25, row 2 col 3). Forward 1 → row 3 col 3 = 'e' (char 30).
        let mut range = Range::point(25);
        let mut annot = TextAnnotations::default();
        range = move_vertically(
            slice,
            range,
            Direction::Forward,
            1,
            Movement::Move,
            &text_fmt,
            &mut annot,
            VerticalMode::Visual,
        );
        assert_eq!(range.cursor(slice), 30);
    }

    /// Cursor backward by one visual row lands on the previous row at the
    /// same column.
    #[test]
    fn visual_backward_within_wrapped_line() {
        let rope = Rope::from("abcdefghijklmnopqrstuvwxyz");
        let slice = rope.slice(..);
        let text_fmt = soft_wrap_fmt(12);

        // Cursor at 'z' (char 25, row 2 col 3). Backward 1 → row 1 col 3 = 'o' (char 14).
        let mut range = Range::point(25);
        let mut annot = TextAnnotations::default();
        range = move_vertically(
            slice,
            range,
            Direction::Backward,
            1,
            Movement::Move,
            &text_fmt,
            &mut annot,
            VerticalMode::Visual,
        );
        assert_eq!(range.cursor(slice), 14);
    }
}
