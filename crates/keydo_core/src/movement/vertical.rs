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

/// Jump the cursor `count` lines (logical or visual) in `dir`, preserving
/// the visual column across shorter target lines. Used by [`Editor`] as
/// the dispatch target for both `gj`/`gk` (logical) and `j`/`k` (visual).
pub type VerticalMotion = fn(
    RopeSlice<'_>,
    Range,
    Direction,
    usize,
    Movement,
    &TextFormat,
    &mut TextAnnotations<'_>,
) -> Range;

/// Move the cursor `count` logical lines up or down, preserving the
/// visual column across shorter target lines via the sticky column on
/// [`Range::old_visual_position`].
///
/// Helix binds this to `gj`/`gk`: `count` always means *logical* lines,
/// so the cursor skips past soft-wrap continuations. When the target line
/// is shorter than the requested column the cursor clamps to the line's
/// last grapheme, but the requested column itself survives for the next
/// jump to a wider line.
#[allow(clippy::too_many_arguments)]
pub fn move_vertically(
    slice: RopeSlice,
    range: Range,
    dir: Direction,
    count: usize,
    behaviour: Movement,
    text_fmt: &TextFormat,
    annotations: &mut TextAnnotations,
) -> Range {
    if count == 0 {
        return range;
    }

    let pos = range.cursor(slice);
    let line_idx = slice.char_to_line(pos);
    let line_start = slice.line_to_char(line_idx);
    let visual_pos = visual_offset_from_block(slice, line_start, pos, text_fmt, annotations).0;

    let mut sticky = range.old_visual_position.unwrap_or(visual_pos);
    sticky.row = sticky.row.max(visual_pos.row);

    let new_pos = jump_textual(slice, line_idx, dir, count, sticky, text_fmt, annotations);
    finish(slice, range, behaviour, new_pos, sticky)
}

/// Like [`move_vertically`], but `count` counts *visual* rows, so a
/// soft-wrapped continuation is its own row. Helix binds this to `j`/`k`.
///
/// When soft-wrap is disabled, visual rows and logical lines coincide and
/// this delegates to [`move_vertically`].
#[allow(clippy::too_many_arguments)]
pub fn move_vertically_visual(
    slice: RopeSlice,
    range: Range,
    dir: Direction,
    count: usize,
    behaviour: Movement,
    text_fmt: &TextFormat,
    annotations: &mut TextAnnotations,
) -> Range {
    if !text_fmt.soft_wrap {
        return move_vertically(slice, range, dir, count, behaviour, text_fmt, annotations);
    }
    if count == 0 {
        return range;
    }

    let pos = range.cursor(slice);
    let line_idx = slice.char_to_line(pos);
    let line_start = slice.line_to_char(line_idx);
    let visual_pos = visual_offset_from_block(slice, line_start, pos, text_fmt, annotations).0;

    let sticky_col = range.old_visual_position.map_or(visual_pos.col, |p| p.col);
    let new_pos =
        jump_visual(slice, line_start, visual_pos, dir, count, sticky_col, text_fmt, annotations);
    // The row slot is unused by the visual path on the next call (the
    // helper reads the absolute row from the cursor), so store 0. This
    // matches helix's storage shape: a single `Option<Position>` field
    // on `Range` covers both the textual path (which uses `row`) and
    // the visual path (which doesn't), at the cost of a dead usize on
    // visual jumps.
    finish(slice, range, behaviour, new_pos, Position::new(0, sticky_col))
}

/// Jump `count` visual rows in `dir` from the cursor's current visual
/// position. Soft-wrap-aware.
///
/// The trick: `char_idx_at_visual_offset` measures the target row from
/// its anchor's *block* (text line + preceding soft-wrap continuations),
/// not from the anchor itself. Anchoring at `block_off` (the block
/// containing the cursor) means the helper's block-relative adjustment
/// is `(0, 0)` and the absolute row `visual_pos.row + count` (forward)
/// or `visual_pos.row - count` (backward) lands at the right spot.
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
) -> usize {
    let row_off = match dir {
        Direction::Forward => visual_pos.row as isize + count as isize,
        Direction::Backward => visual_pos.row as isize - count as isize,
    };
    let (mut new_pos, virtual_rows) =
        char_idx_at_visual_offset(slice, block_off, row_off, sticky_col, text_fmt, annotations);
    // Step over virtual rows so a forward jump lands on the next real
    // text line instead of the empty row above it. Backward has nothing
    // to step over: the helper already walks into the previous block if
    // needed.
    if dir == Direction::Forward && virtual_rows != 0 {
        new_pos += 1;
    }
    new_pos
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
) -> usize {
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
    char_idx_at_visual_block_offset(
        line,
        new_line_start,
        sticky.row,
        sticky.col,
        text_fmt,
        annotations,
    )
    .0
}

/// Apply the per-cursor finishing touch: skip extending past blank lines,
/// then move the cursor and store the sticky column for the next jump.
fn finish(
    slice: RopeSlice,
    range: Range,
    behaviour: Movement,
    new_pos: usize,
    sticky_out: Position,
) -> Range {
    // Extending the selection past the end of a blank line is a no-op so
    // the anchor doesn't get dragged through line endings.
    if behaviour == Movement::Extend && slice.line(slice.char_to_line(new_pos)).len_chars() == 0 {
        return range;
    }
    let mut result = range.put_cursor(slice, new_pos, behaviour == Movement::Extend);
    result.old_visual_position = Some(sticky_out);
    result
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
    fn textual(
        slice: RopeSlice<'_>,
        range: Range,
        dir: Direction,
        count: usize,
        behaviour: Movement,
    ) -> Range {
        let text_fmt = TextFormat::default();
        let mut annotations = TextAnnotations::default();
        move_vertically(slice, range, dir, count, behaviour, &text_fmt, &mut annotations)
    }

    #[test]
    fn textual_clamps_cursor_to_shorter_line_but_remembers_column() {
        let rope = Rope::from("hello\nhi\nworld\n");
        let slice = rope.slice(..);

        // Start on the second 'l' (col 3) of "hello".
        let range = textual(slice, Range::point(3), Direction::Forward, 1, Movement::Move);
        // The cursor clamps to the end of the shorter "hi", but the stored
        // sticky column survives — the next jump to a wider line restores it.
        assert_eq!(range.cursor(slice), slice.line_to_char(1) + 2);
        assert_eq!(range.old_visual_position, Some(Position::new(0, 3)));

        let range = textual(slice, range, Direction::Forward, 1, Movement::Move);
        // "world" is wider: column 3 restored.
        assert_eq!(range.cursor(slice), slice.line_to_char(2) + 3);
    }

    #[test]
    fn textual_clamps_at_last_line() {
        let rope = Rope::from("one\ntwo");
        let slice = rope.slice(..);

        let range = textual(slice, Range::point(0), Direction::Forward, 10, Movement::Move);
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
        range = textual(slice, range, Direction::Forward, 1, Movement::Move);
        assert_eq!(range.cursor(slice), slice.line_to_char(1) + 8);

        // Down 1: "which" is shorter → clamp to col 5, sticky col still 8.
        range = textual(slice, range, Direction::Forward, 1, Movement::Move);
        assert_eq!(range.cursor(slice), slice.line_to_char(2) + 5);
        assert_eq!(range.old_visual_position, Some(Position::new(0, 8)));

        // Down 1: "is merely alphabetic" is wider → col 8 restored.
        range = textual(slice, range, Direction::Forward, 1, Movement::Move);
        assert_eq!(range.cursor(slice), slice.line_to_char(3) + 8);

        // Big jump up restores col 8 at the start.
        range = textual(slice, range, Direction::Backward, 999, Movement::Move);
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
        let mut range = textual(slice, Range::point(4), Direction::Forward, 1, Movement::Move);
        range = textual(slice, range, Direction::Forward, 1, Movement::Move);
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
        range = textual(slice, range, Direction::Forward, 1, Movement::Move);
        assert_eq!(range.cursor(slice), slice.line_to_char(3));
        assert_eq!(range.old_visual_position, Some(Position::new(0, 3)));
    }

    /// Extend keeps the anchor and still stores the sticky column for the next jump.
    #[test]
    fn textual_extend_records_sticky_column() {
        let rope = Rope::from("hello\nhi\nworld\n");
        let slice = rope.slice(..);

        // Cursor on 'o' of "hello" with extend behavior so anchor stays put.
        let range = textual(
            slice,
            Range::new(slice.line_to_char(0) + 4, slice.line_to_char(0) + 4),
            Direction::Forward,
            1,
            Movement::Extend,
        );
        // Anchor preserved at the original column.
        assert_eq!(range.anchor, slice.line_to_char(0) + 4);
        // Cursor clamps to the end of the shorter "hi".
        assert_eq!(range.cursor(slice), slice.line_to_char(1) + 2);
        // Sticky column tracks the *requested* column (4), not the clamped one
        // (2) — the next jump restores it when the target line is wider.
        assert_eq!(range.old_visual_position, Some(Position::new(0, 4)));
    }

    /// With soft-wrap off, `move_vertically_visual` produces identical
    /// results to `move_vertically` (visual rows and logical lines
    /// coincide).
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
        );
        let rhs = move_vertically_visual(
            slice,
            range,
            Direction::Forward,
            1,
            Movement::Move,
            &text_fmt,
            &mut b_annot,
        );
        assert_eq!(lhs, rhs);
    }

    /// Build a TextFormat with soft-wrap forced on at a given viewport width,
    /// using the production default `wrap_indicator` from
    /// [`crate::config::EditorConfig`] so the visual layout matches what
    /// `Editor::move_visual_line_down` exercises. If the production default
    /// ever changes, the tests track it automatically.
    fn soft_wrap_fmt(width: u16) -> TextFormat {
        let wrap_indicator = crate::config::EditorConfig::default().soft_wrap.wrap_indicator;
        TextFormat {
            soft_wrap: true,
            viewport_width: width,
            wrap_indicator: Box::from(wrap_indicator.as_str()),
            ..TextFormat::default()
        }
    }

    /// Cursor at a wrapped visual row moves down one visual row at the same
    /// column when the next row sits inside the same logical line. The default
    /// wrap_indicator (`"-> "`) takes cols 0..=2 of each wrapped row, so chars
    /// start at col 3 — this test pins that accounting.
    #[test]
    fn visual_within_wrapped_line() {
        // 26 letters, viewport 12, production wrap_indicator "-> ". Layout:
        //   row 0: "abcdefghijkl"      (cols 0-11, 12 chars)
        //   row 1: "-> " + "mnopqrstu" (cols 0-2 wrap_ind, cols 3-11 = 9 chars)
        //   row 2: "-> " + "vwxyz"     (cols 0-2 wrap_ind, cols 3-7  = 5 chars)
        // Cursor at 'n' (char 13, row 1 col 4). Forward 1 → row 2 col 4 = 'w'
        // (char 22). Sticky col resets to 4.
        let rope = Rope::from("abcdefghijklmnopqrstuvwxyz");
        let slice = rope.slice(..);
        let text_fmt = soft_wrap_fmt(12);
        assert!(text_fmt.soft_wrap);

        let mut range = Range::point(13);
        let mut annot = TextAnnotations::default();
        range = move_vertically_visual(
            slice,
            range,
            Direction::Forward,
            1,
            Movement::Move,
            &text_fmt,
            &mut annot,
        );
        assert_eq!(range.cursor(slice), 22);
        assert_eq!(range.old_visual_position, Some(Position::new(0, 4)));
    }

    /// Cursor on the last wrapped row of a logical line drops to the same
    /// visual column on the next line.
    #[test]
    fn visual_crosses_line_boundary() {
        // Line 0 = "abcdefghijklmnopqrstuvwxyz" wraps to rows 0,1,2 (with
        // wrap_ind at cols 0-2 of each). Line 1 = "bcde\n" is short and
        // fits on row 3 starting at col 0 (no wrap_ind at line starts).
        let rope = Rope::from("abcdefghijklmnopqrstuvwxyz\nbcde\n");
        let slice = rope.slice(..);
        let text_fmt = soft_wrap_fmt(12);

        // Cursor at 'z' (char 25, row 2 col 5). Forward 1 → row 3 col 5.
        // Row 3 = "bcde\n" cols 0..=4; col 5 is past the line end, so the
        // cursor clamps to the trailing '\n' at col 4 (char 31).
        let mut range = Range::point(25);
        let mut annot = TextAnnotations::default();
        range = move_vertically_visual(
            slice,
            range,
            Direction::Forward,
            1,
            Movement::Move,
            &text_fmt,
            &mut annot,
        );
        assert_eq!(range.cursor(slice), 31);
    }

    /// Cursor backward by one visual row lands on the previous row at the
    /// same column.
    #[test]
    fn visual_backward_within_wrapped_line() {
        let rope = Rope::from("abcdefghijklmnopqrstuvwxyz");
        let slice = rope.slice(..);
        let text_fmt = soft_wrap_fmt(12);

        // Cursor at 'z' (char 25, row 2 col 5). Backward 1 → row 1 col 5
        // = 'q' (chars 12..=20 on row 1: mnopqrstu → col 5 = 'q' at char 16).
        let mut range = Range::point(25);
        let mut annot = TextAnnotations::default();
        range = move_vertically_visual(
            slice,
            range,
            Direction::Backward,
            1,
            Movement::Move,
            &text_fmt,
            &mut annot,
        );
        assert_eq!(range.cursor(slice), 16);
    }
}
