//! What movement plugins share: finding brackets and pairs, moving by row, and naming directions.
//!
//! A motion belongs here when more than one movement can use it as it is, or when it needs what
//! only core has. How a selection moves by character, word or line differs between movements, so
//! each has its own, which [`Editor::transform_selection`] applies to every range.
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
//! [`Editor::transform_selection`]: crate::tui::widget::editor::Editor::transform_selection

use ropey::RopeSlice;

use crate::selection::Range;

pub mod bracket;
pub mod case;
pub mod increment;
pub mod indent;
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
    fn skip_while_finds_first_non_matching_char() {
        let rope = Rope::from("  ab  ");
        let slice = rope.slice(..);

        assert_eq!(skip_while(slice, 0, |c| c.is_whitespace()), Some(2));
        assert_eq!(backwards_skip_while(slice, slice.len_chars(), |c| c.is_whitespace()), Some(4));
        // Everything matches: no boundary found.
        assert_eq!(skip_while(slice, 4, |c| c.is_whitespace()), None);
    }
}
