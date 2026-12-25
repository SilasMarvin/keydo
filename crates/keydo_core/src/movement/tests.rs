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
