use ropey::Rope;

use super::*;

#[test]
fn next_word_start_selects_word_and_trailing_whitespace() {
    let rope = Rope::from("Hello world");
    let slice = rope.slice(..);

    let range = move_next_word_start(slice, Range::point(0), 1, Movement::Move);
    // Selects "Hello " with the head at the start of "world".
    assert_eq!((range.anchor, range.head), (0, 6));
    assert_eq!(range.cursor(slice), 5);
}

#[test]
fn next_word_start_stops_at_punctuation() {
    let rope = Rope::from("foo.bar");
    let slice = rope.slice(..);

    let range = move_next_word_start(slice, Range::point(0), 1, Movement::Move);
    assert_eq!((range.anchor, range.head), (0, 3));
}

#[test]
fn next_long_word_start_skips_punctuation() {
    let rope = Rope::from("foo.bar baz");
    let slice = rope.slice(..);

    let range = move_next_long_word_start(slice, Range::point(0), 1, Movement::Move);
    assert_eq!((range.anchor, range.head), (0, 8));
}

#[test]
fn next_word_end_selects_to_word_end() {
    let rope = Rope::from("Hello world");
    let slice = rope.slice(..);

    let range = move_next_word_end(slice, Range::point(0), 1, Movement::Move);
    assert_eq!((range.anchor, range.head), (0, 5));
    assert_eq!(range.cursor(slice), 4);

    let range = move_next_word_end(slice, range, 1, Movement::Move);
    assert_eq!(range.head, 11);
}

#[test]
fn prev_word_start_selects_backwards() {
    let rope = Rope::from("Hello world");
    let slice = rope.slice(..);

    // Cursor on 'w' of "world".
    let range = move_prev_word_start(slice, Range::point(6), 1, Movement::Move);
    assert_eq!(range.head, 0);
    assert!(range.anchor > range.head);
    assert_eq!(range.cursor(slice), 0);
}

#[test]
fn word_motion_with_count_applies_repeatedly() {
    let rope = Rope::from("one two three four");
    let slice = rope.slice(..);

    let range = move_next_word_start(slice, Range::point(0), 3, Movement::Move);
    // Head lands at the start of "four".
    assert_eq!(range.head, 14);
}

#[test]
fn word_motion_clamps_at_document_end() {
    let rope = Rope::from("one two");
    let slice = rope.slice(..);

    let range = move_next_word_start(slice, Range::point(0), 10, Movement::Move);
    assert_eq!(range.head, slice.len_chars());
}

#[test]
fn word_motion_across_newlines() {
    let rope = Rope::from("one\ntwo");
    let slice = rope.slice(..);

    // First `w` stops before the line ending (helix semantics)...
    let range = move_next_word_start(slice, Range::point(0), 1, Movement::Move);
    assert_eq!(range.head, 3);
    // ...and the next one skips the newline and selects "two".
    let range = move_next_word_start(slice, range, 1, Movement::Move);
    assert_eq!((range.anchor, range.head), (4, 7));
}

#[test]
fn extending_a_word_motion_keeps_the_anchor() {
    let rope = Rope::from("one two three");
    let slice = rope.slice(..);

    let range = move_next_word_end(slice, Range::new(1, 3), 1, Movement::Extend);
    assert_eq!((range.anchor, range.head), (1, 7));
    let range = move_prev_word_start(slice, Range::new(6, 7), 1, Movement::Extend);
    assert_eq!((range.anchor, range.head), (7, 4));
}
