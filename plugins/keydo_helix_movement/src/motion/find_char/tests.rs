use ropey::Rope;

use super::*;

#[test]
fn find_next_char_lands_on_the_char() {
    // h0 e1 l2 l3 o4 ' '5 w6 o7 r8 l9 d10
    let rope = Rope::from("hello world");
    let slice = rope.slice(..);

    let range = find_next_char(slice, Range::point(0), 'o', 1, Movement::Move);
    assert_eq!(range.cursor(slice), 4);
    // Count finds the nth occurrence.
    let range = find_next_char(slice, Range::point(0), 'o', 2, Movement::Move);
    assert_eq!(range.cursor(slice), 7);
    // Not found leaves the range untouched.
    let range = find_next_char(slice, Range::point(0), 'z', 1, Movement::Move);
    assert_eq!(range, Range::point(0));
}

#[test]
fn find_next_char_skips_the_char_under_the_cursor() {
    let rope = Rope::from("oxo");
    let slice = rope.slice(..);
    // Cursor on the first 'o'; `f o` finds the *next* one, not itself.
    let range = find_next_char(slice, Range::point(0), 'o', 1, Movement::Move);
    assert_eq!(range.cursor(slice), 2);
}

#[test]
fn find_till_char_stops_before_and_advances_on_repeat() {
    // a0 -1 b2 -3 c4 -5 d6
    let rope = Rope::from("a-b-c-d");
    let slice = rope.slice(..);

    let range = find_till_char(slice, Range::point(0), '-', 1, Movement::Move);
    assert_eq!(range.cursor(slice), 2); // just before the first '-'
    // Repeating from there advances to before the next '-' (does not stick).
    let range = find_till_char(slice, range, '-', 1, Movement::Move);
    assert_eq!(range.cursor(slice), 4);
}

#[test]
fn find_prev_and_till_prev_char() {
    // h0 e1 l2 l3 o4 ' '5 w6 o7 r8 l9 d10
    let rope = Rope::from("hello world");
    let slice = rope.slice(..);

    // From 'd' (10), `F l` lands on the nearest earlier 'l' (9).
    let range = find_prev_char(slice, Range::point(10), 'l', 1, Movement::Move);
    assert_eq!(range.cursor(slice), 9);
    // `2 F l` skips to the 'l' at 3.
    let range = find_prev_char(slice, Range::point(10), 'l', 2, Movement::Move);
    assert_eq!(range.cursor(slice), 3);
    // `T h` lands just after the 'h' at 0.
    let range = till_prev_char(slice, Range::point(10), 'h', 1, Movement::Move);
    assert_eq!(range.cursor(slice), 1);
}

#[test]
fn find_char_crosses_newlines_and_handles_multibyte() {
    let rope = Rope::from("ab\ncd");
    let slice = rope.slice(..);
    // a0 b1 \n2 c3 d4 — find crosses the line ending.
    let range = find_next_char(slice, Range::point(0), 'c', 1, Movement::Move);
    assert_eq!(range.cursor(slice), 3);

    // é is a single char; 'b' sits one past it.
    let rope = Rope::from("aéb");
    let slice = rope.slice(..);
    let range = find_next_char(slice, Range::point(0), 'b', 1, Movement::Move);
    assert_eq!(range.cursor(slice), 2);
}

#[test]
fn find_char_extend_keeps_the_anchor() {
    let rope = Rope::from("hello");
    let slice = rope.slice(..);
    // Move collapses to a point at the old cursor then extends to the target.
    let range = find_next_char(slice, Range::point(0), 'l', 1, Movement::Extend);
    assert_eq!(range.anchor, 0);
    assert_eq!(range.cursor(slice), 2);
}
