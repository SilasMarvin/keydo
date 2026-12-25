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
