//! What movement plugins share: finding brackets and pairs, moving by row, and reshaping and
//! editing what is selected.
//!
//! Something belongs in core when more than one kind of movement could use it as it is, or when it
//! needs what only core has, such as the layout of the text. Where a motion by character,
//! word or line leaves the selection differs between movements, so each plugin has its own. An
//! `Editor` applies them with [`transform_selection`] and [`transform_selection_by_row`].
//!
//! These functions are free of any widget state, so they can be tested against plain ropes.
//!
//! # Naming
//!
//! Core and the bundled movements name motions alike:
//!
//! - `move_*` is a relative displacement: the destination is measured from the current cursor
//!   (chars, lines, words, paragraphs, pages). Repeating one keeps moving, and a count multiplies
//!   it.
//! - `goto_*` is an absolute landmark: the destination is a fixed place (line start/end, file
//!   start, last line, matching bracket) no matter where the cursor is. A count never repeats a
//!   goto; where one applies (`goto_line`, `goto_column`) it selects the landmark instead.
//! - `extend_*`/`shrink_*`/`collapse_*` reshape the selection rather than move the cursor.
//! - `select_*` replaces the selection with something at the cursor, such as a word.
//!
//! `align_*` and `scroll_*` move the viewport instead of the cursor.
//!
//! [`transform_selection`]: crate::tui::widget::editor::Editor::transform_selection
//! [`transform_selection_by_row`]: crate::tui::widget::editor::Editor::transform_selection_by_row

use ropey::RopeSlice;

use crate::selection::Range;

pub mod bracket;
pub mod case;
pub mod increment;
pub(crate) mod indent;
pub(crate) mod line_copy;
pub mod pair;
pub mod vertical;

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum Direction {
    Forward,
    Backward,
}

impl Direction {
    /// The other direction.
    #[must_use]
    pub fn reversed(self) -> Self {
        match self {
            Self::Forward => Self::Backward,
            Self::Backward => Self::Forward,
        }
    }
}

#[derive(Copy, Clone, PartialEq, Eq)]
pub enum Movement {
    Extend,
    Move,
}

/// Move the cursor to the start of 1-based `line`, clamped to the last
/// (non-blank) line of the document.
pub fn goto_line(slice: RopeSlice, range: Range, line: usize, behaviour: Movement) -> Range {
    let line = line.saturating_sub(1).min(last_nonblank_line(slice));
    let pos = slice.line_to_char(line);
    range.put_cursor(slice, pos, behaviour == Movement::Extend)
}

/// Index of the last line of the document, skipping a blank final line — the
/// phantom line a trailing newline leaves behind. Only the final line is
/// inspected: `"a\n\n"` reports line 1, which is itself blank.
pub fn last_nonblank_line(slice: RopeSlice) -> usize {
    if slice.line(slice.len_lines() - 1).len_chars() == 0 {
        slice.len_lines().saturating_sub(2)
    } else {
        slice.len_lines() - 1
    }
}

/// Select the full line(s) the range covers, line ending included, and `count - 1` lines below. If
/// the range already covers exactly those lines, extend it by `count` lines.
pub fn extend_line_below(slice: RopeSlice, range: Range, count: usize) -> Range {
    let line_start = |line: usize| slice.line_to_char(line.min(slice.len_lines()));
    let (start_line, end_line) = range.line_range(slice);
    let start = line_start(start_line);
    let covers_lines = range.from() == start && range.to() == line_start(end_line + 1);
    let last_line = if covers_lines { end_line + count } else { end_line + count.max(1) - 1 };

    Range::new(start, line_start(last_line + 1))
}

/// Collapse the range to a point at its block cursor.
pub fn collapse_selection(slice: RopeSlice, range: Range) -> Range {
    Range::point(range.cursor(slice))
}

/// Extend the range to cover the full lines it touches, line endings
/// included, preserving its direction.
pub fn extend_to_line_bounds(slice: RopeSlice, range: Range) -> Range {
    let (start_line, end_line) = range.line_range(slice);
    let start = slice.line_to_char(start_line);
    let end = slice.line_to_char((end_line + 1).min(slice.len_lines()));
    Range::new(start, end).with_direction(range.direction())
}

/// Shrink the range to line boundaries inside it: partially-covered lines at
/// either end are dropped. Single-line ranges are left untouched.
pub fn shrink_to_line_bounds(slice: RopeSlice, range: Range) -> Range {
    let (start_line, end_line) = range.line_range(slice);
    if start_line == end_line {
        return range;
    }

    let mut start = slice.line_to_char(start_line);
    // A partially-covered first line is dropped from the selection.
    if start != range.from() {
        start = slice.line_to_char((start_line + 1).min(slice.len_lines()));
    }
    // The end sits one past the covered lines' line ending; if the last line
    // is only partially covered, drop it.
    let mut end = slice.line_to_char((end_line + 1).min(slice.len_lines()));
    if end != range.to() {
        end = slice.line_to_char(end_line);
    }

    Range::new(start, end).with_direction(range.direction())
}

/// Index of the first char at or after `pos` that fails `fun`, or `None` if
/// every char through the end of the document matches.
pub fn skip_while<F>(slice: RopeSlice, pos: usize, fun: F) -> Option<usize>
where
    F: Fn(char) -> bool,
{
    let mut chars = slice.chars_at(pos).enumerate();
    chars.find_map(|(i, c)| if !fun(c) { Some(pos + i) } else { None })
}

/// Index one past the last char before `pos` that fails `fun`, scanning
/// backwards, or `None` if every char back to the document start matches.
pub fn backwards_skip_while<F>(slice: RopeSlice, pos: usize, fun: F) -> Option<usize>
where
    F: Fn(char) -> bool,
{
    let mut chars_starting_from_next = slice.chars_at(pos);
    let mut backwards = std::iter::from_fn(|| chars_starting_from_next.prev()).enumerate();
    backwards.find_map(|(i, c)| if !fun(c) { Some(pos.saturating_sub(i)) } else { None })
}

#[cfg(test)]
mod tests {
    use ropey::Rope;

    use super::*;

    #[test]
    fn last_nonblank_line_skips_the_line_a_trailing_newline_creates() {
        // The distinction the status line's scroll percent divides by: with a
        // trailing newline `len_lines` counts an extra empty line, and treating
        // that as the end makes the real last line read as short of the bottom.
        let cases = [
            ("a\nb\nc\n", 2, "trailing newline: the empty line does not count"),
            ("a\nb\nc", 2, "no trailing newline: the last line is content"),
            ("a", 0, "single line"),
            ("a\n", 0, "single line with a trailing newline"),
            ("", 0, "empty document"),
        ];
        for (text, expected, why) in cases {
            let rope = Rope::from(text);
            assert_eq!(last_nonblank_line(rope.slice(..)), expected, "{why}");
        }
    }

    #[test]
    fn goto_line_is_one_based_and_clamps() {
        let rope = Rope::from("one\ntwo\nthree\n");
        let slice = rope.slice(..);

        let range = goto_line(slice, Range::point(0), 2, Movement::Move);
        assert_eq!(range.cursor(slice), 4);
        // Past the end: clamps to the last non-blank line.
        let range = goto_line(slice, Range::point(0), 99, Movement::Move);
        assert_eq!(range.cursor(slice), 8);
        // 0 behaves like 1.
        let range = goto_line(slice, Range::point(8), 0, Movement::Move);
        assert_eq!(range.cursor(slice), 0);
    }

    #[test]
    fn extend_line_below_selects_full_line_then_grows() {
        let rope = Rope::from("one\ntwo\nthree\n");
        let slice = rope.slice(..);

        let range = extend_line_below(slice, Range::point(1), 1);
        assert_eq!((range.from(), range.to()), (0, 4));

        // Repeating extends one line further.
        let range = extend_line_below(slice, range, 1);
        assert_eq!((range.from(), range.to()), (0, 8));
    }

    #[test]
    fn extend_line_below_with_a_count_matches_repeating_it() {
        let rope = Rope::from("one\ntwo\nthree\nfour\nfive");
        let slice = rope.slice(..);

        for start in [Range::point(1), Range::new(0, 4), Range::new(2, 6), Range::new(6, 2)] {
            let mut repeated = start;
            for count in 1..=7 {
                repeated = extend_line_below(slice, repeated, 1);
                assert_eq!(extend_line_below(slice, start, count), repeated, "{start:?} x{count}");
            }
        }
    }

    #[test]
    fn collapse_selection_returns_point_at_cursor() {
        let rope = Rope::from("Hello world");
        let slice = rope.slice(..);

        let range = Range::new(0, 4);
        let collapsed = collapse_selection(slice, range);
        assert!(collapsed.is_empty());
        assert_eq!(collapsed.head, range.cursor(slice));
    }

    #[test]
    fn extend_to_line_bounds_covers_full_lines() {
        let rope = Rope::from("one\ntwo\nthree\n");
        let slice = rope.slice(..);

        // "wo" inside "two".
        let range = extend_to_line_bounds(slice, Range::new(5, 7));
        assert_eq!((range.from(), range.to()), (4, 8));

        // Direction is preserved for backwards ranges.
        let range = extend_to_line_bounds(slice, Range::new(7, 5));
        assert_eq!((range.from(), range.to()), (4, 8));
        assert_eq!(range.direction(), Direction::Backward);
    }

    #[test]
    fn shrink_to_line_bounds_drops_partial_lines() {
        let rope = Rope::from("one\ntwo\nthree\n");
        let slice = rope.slice(..);

        // From inside "one" to past "two"'s line ending: the partial first
        // line is dropped, "two\n" remains.
        let range = shrink_to_line_bounds(slice, Range::new(1, 8));
        assert_eq!((range.from(), range.to()), (4, 8));

        // From the start of "one" to inside "three": the partial last line
        // is dropped.
        let range = shrink_to_line_bounds(slice, Range::new(0, 10));
        assert_eq!((range.from(), range.to()), (0, 8));

        // A single-line range is left untouched.
        let range = shrink_to_line_bounds(slice, Range::new(5, 7));
        assert_eq!((range.from(), range.to()), (5, 7));
    }

    #[test]
    fn skip_while_finds_first_non_matching_char() {
        let rope = Rope::from("  ab  ");
        let slice = rope.slice(..);

        assert_eq!(skip_while(slice, 0, |c| c.is_whitespace()), Some(2));
        assert_eq!(backwards_skip_while(slice, slice.len_chars(), |c| c.is_whitespace()), Some(4));
        // Everything matches: no boundary found.
        assert_eq!(skip_while(slice, 4, |c| c.is_whitespace()), None);
    }
}
