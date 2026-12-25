//! Helix's motions of a selection: each takes the text and one range, and returns the range moved.
//!
//! Use one on every range with
//! [`Editor::transform_selection`](keydo_core::tui::widget::editor::Editor::transform_selection).
//! Motions by row, which need the text's layout, are methods of the `Editor`. Names follow the
//! [`movement`](keydo_core::movement) module.

use keydo_core::graphemes::nth_next_grapheme_boundary;
use keydo_core::graphemes::nth_prev_grapheme_boundary;
use keydo_core::graphemes::prev_grapheme_boundary;
use keydo_core::line_ending;
use keydo_core::movement::Movement;
use keydo_core::movement::bracket::matching_bracket;
use keydo_core::movement::last_nonblank_line;
use keydo_core::selection::Range;
use keydo_core::syntax::Syntax;
use keydo_stdx::rope::RopeSliceExt;
use ropey::RopeSlice;

pub mod find_char;
pub mod paragraph;
pub mod word;

/// Move the cursor left by `count` graphemes.
pub fn move_char_left(slice: RopeSlice, range: Range, count: usize, behaviour: Movement) -> Range {
    let pos = nth_prev_grapheme_boundary(slice, range.cursor(slice), count);
    range.put_cursor(slice, pos, behaviour == Movement::Extend)
}

/// Move the cursor right by `count` graphemes.
pub fn move_char_right(slice: RopeSlice, range: Range, count: usize, behaviour: Movement) -> Range {
    let pos = nth_next_grapheme_boundary(slice, range.cursor(slice), count);
    range.put_cursor(slice, pos, behaviour == Movement::Extend)
}

/// Move the cursor to the first column of the line it is on.
pub fn goto_line_start(slice: RopeSlice, range: Range, behaviour: Movement) -> Range {
    let line = range.cursor_line(slice);
    let pos = slice.line_to_char(line);
    range.put_cursor(slice, pos, behaviour == Movement::Extend)
}

/// Move the cursor to the last grapheme of the line it is on (before the
/// line ending).
pub fn goto_line_end(slice: RopeSlice, range: Range, behaviour: Movement) -> Range {
    let line = range.cursor_line(slice);
    let line_start = slice.line_to_char(line);
    let pos = prev_grapheme_boundary(slice, line_ending::line_end_char_index(&slice, line))
        .max(line_start);
    range.put_cursor(slice, pos, behaviour == Movement::Extend)
}

/// Move the cursor one past the last grapheme of the line (onto the line
/// ending). Insert-mode `End` semantics.
pub fn goto_line_end_newline(slice: RopeSlice, range: Range, behaviour: Movement) -> Range {
    let line = range.cursor_line(slice);
    let pos = line_ending::line_end_char_index(&slice, line);
    range.put_cursor(slice, pos, behaviour == Movement::Extend)
}

/// Move the cursor to the first non-whitespace grapheme of the line it is on.
pub fn goto_first_nonwhitespace(slice: RopeSlice, range: Range, behaviour: Movement) -> Range {
    let line = range.cursor_line(slice);
    let line_start = slice.line_to_char(line);
    let pos = match slice.line(line).first_non_whitespace_char() {
        Some(offset) => line_start + offset,
        None => line_start,
    };
    range.put_cursor(slice, pos, behaviour == Movement::Extend)
}

/// Move the cursor to the start of the document.
pub fn goto_file_start(slice: RopeSlice, range: Range, behaviour: Movement) -> Range {
    range.put_cursor(slice, 0, behaviour == Movement::Extend)
}

/// Move the cursor to the start of the last (non-blank) line of the document.
pub fn goto_last_line(slice: RopeSlice, range: Range, behaviour: Movement) -> Range {
    let pos = slice.line_to_char(last_nonblank_line(slice));
    range.put_cursor(slice, pos, behaviour == Movement::Extend)
}

/// Move the cursor to 1-based `column` on its line, clamped to the line
/// ending.
pub fn goto_column(slice: RopeSlice, range: Range, column: usize, behaviour: Movement) -> Range {
    let line = range.cursor_line(slice);
    let line_start = slice.line_to_char(line);
    let line_end = line_ending::line_end_char_index(&slice, line);
    let pos = nth_next_grapheme_boundary(slice, line_start, column.saturating_sub(1)).min(line_end);
    range.put_cursor(slice, pos, behaviour == Movement::Extend)
}

/// Move the cursor to the bracket matching the one under it. No-op when the
/// cursor is not on a bracket or the match is not found.
/// `syntax` is the text's tree, by which brackets in strings and operators such as `<` are told
/// from those that pair.
pub fn goto_matching_bracket(
    slice: RopeSlice,
    syntax: Option<&Syntax>,
    range: Range,
    behaviour: Movement,
) -> Range {
    match matching_bracket(slice, syntax, range.cursor(slice)) {
        Some(pos) => range.put_cursor(slice, pos, behaviour == Movement::Extend),
        None => range,
    }
}

#[cfg(test)]
mod tests {
    use ropey::Rope;

    use super::*;

    #[test]
    fn horizontal_moves_by_grapheme() {
        // "e\u{0301}" is two chars (e + combining acute) but one grapheme.
        let rope = Rope::from("ae\u{0301}b");
        let slice = rope.slice(..);

        let range = Range::point(0);
        let range = move_char_right(slice, range, 1, Movement::Move);
        assert_eq!(range.head, 1);
        let range = move_char_right(slice, range, 1, Movement::Move);
        assert_eq!(range.head, 3);
        let range = move_char_left(slice, range, 1, Movement::Move);
        assert_eq!(range.head, 1);
    }

    #[test]
    fn horizontal_move_clamps_at_bounds() {
        let rope = Rope::from("ab");
        let slice = rope.slice(..);

        let range = move_char_left(slice, Range::point(0), 5, Movement::Move);
        assert_eq!(range.head, 0);
        let range = move_char_right(slice, Range::point(0), 5, Movement::Move);
        assert_eq!(range.head, 2);
    }

    #[test]
    fn goto_line_start_and_end() {
        let rope = Rope::from("first\nsecond\n");
        let slice = rope.slice(..);

        // Cursor on 'c' of "second".
        let range = Range::point(8);
        let range_start = goto_line_start(slice, range, Movement::Move);
        assert_eq!(range_start.cursor(slice), 6);

        let range_end = goto_line_end(slice, range, Movement::Move);
        // Last grapheme of "second" is 'd' at char 11.
        assert_eq!(range_end.cursor(slice), 11);
    }

    #[test]
    fn goto_first_nonwhitespace_skips_indent() {
        let rope = Rope::from("    indented\n");
        let slice = rope.slice(..);

        let range = goto_first_nonwhitespace(slice, Range::point(9), Movement::Move);
        assert_eq!(range.cursor(slice), 4);
    }

    #[test]
    fn goto_file_start_and_last_line() {
        let rope = Rope::from("one\ntwo\nthree\n");
        let slice = rope.slice(..);

        let range = goto_file_start(slice, Range::point(9), Movement::Move);
        assert_eq!(range.cursor(slice), 0);

        let range = goto_last_line(slice, Range::point(0), Movement::Move);
        // Trailing newline means the final blank line is skipped: land on "three".
        assert_eq!(range.cursor(slice), slice.line_to_char(2));
    }

    #[test]
    fn goto_line_end_newline_lands_on_line_ending() {
        let rope = Rope::from("first\nsecond\n");
        let slice = rope.slice(..);

        // Cursor on 'c' of "second"; End lands on the '\n' after "second".
        let range = goto_line_end_newline(slice, Range::point(8), Movement::Move);
        assert_eq!(range.cursor(slice), 12);
    }

    #[test]
    fn matching_bracket_jumps_both_ways_and_nests() {
        let rope = Rope::from("fn foo(bar, (baz))");
        let slice = rope.slice(..);

        // Outer '(' at 6 jumps to the outer ')' at 17.
        let range = goto_matching_bracket(slice, None, Range::point(6), Movement::Move);
        assert_eq!(range.cursor(slice), 17);
        // ...and back.
        let range = goto_matching_bracket(slice, None, range, Movement::Move);
        assert_eq!(range.cursor(slice), 6);

        // Inner '(' at 12 jumps to the inner ')' at 16.
        let range = goto_matching_bracket(slice, None, Range::point(12), Movement::Move);
        assert_eq!(range.cursor(slice), 16);

        // Not on a bracket: no-op.
        let range = goto_matching_bracket(slice, None, Range::point(0), Movement::Move);
        assert_eq!(range.cursor(slice), 0);
    }

    #[test]
    fn goto_column_is_one_based_and_clamps() {
        let rope = Rope::from("hello\nworld\n");
        let slice = rope.slice(..);

        let range = goto_column(slice, Range::point(1), 4, Movement::Move);
        assert_eq!(range.cursor(slice), 3);
        // Clamps to the line ending.
        let range = goto_column(slice, Range::point(1), 99, Movement::Move);
        assert_eq!(range.cursor(slice), 5);
    }
}
