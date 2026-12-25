use ropey::Rope;

use super::*;

fn pos(line: u32, character: u32) -> Position {
    Position { line, character }
}

#[test]
fn an_astral_char_counts_as_two_utf16_units() {
    // The emoji is one char but two UTF-16 code units, so 'b' is char 2, column 3.
    let rope = Rope::from_str("a😀b\n");
    assert_eq!(position_to_char(rope.slice(..), pos(0, 3)), Some(2));
}

#[test]
fn a_column_past_the_line_end_clamps_to_that_line() {
    let rope = Rope::from_str("ab\ncd\n");

    let clamped = position_to_char(rope.slice(..), pos(0, 99)).expect("line 0 exists");

    assert_eq!(clamped, 2, "the end of \"ab\", before its newline");
    assert_eq!(rope.char(clamped), '\n', "and the newline is still the next char");
}

#[test]
fn a_crlf_line_end_is_not_counted_either() {
    let rope = Rope::from_str("ab\r\ncd\r\n");

    let clamped = position_to_char(rope.slice(..), pos(0, 99)).expect("line 0 exists");

    assert_eq!(clamped, 2, "before the carriage return, not after it");
}

#[test]
fn a_line_the_document_lacks_is_rejected() {
    let rope = Rope::from_str("ab\n");
    assert_eq!(position_to_char(rope.slice(..), pos(9, 0)), None);
}

#[test]
fn a_range_round_trips() {
    let rope = Rope::from_str("let x = 1;\nlet y = 2;\n");
    let range = Range { start: pos(1, 4), end: pos(1, 5) };
    assert_eq!(range_to_chars(rope.slice(..), range), Some(15..16));
}

#[test]
fn an_inverted_range_is_normalized_rather_than_panicking() {
    let rope = Rope::from_str("abcdef\n");
    let range = Range { start: pos(0, 4), end: pos(0, 1) };
    let chars = range_to_chars(rope.slice(..), range).expect("both lines exist");
    assert!(chars.start <= chars.end);
}

#[test]
fn a_char_offset_becomes_the_position_it_came_from() {
    let rope = Rope::from_str("fn main() {\n    let x = 1;\n}\n");
    let text = rope.slice(..);

    for offset in 0..text.len_chars() {
        let position = char_to_position(text, offset);
        assert_eq!(
            position_to_char(text, position),
            Some(offset),
            "offset {offset} did not survive the round trip"
        );
    }
}

#[test]
fn a_column_past_an_emoji_is_counted_in_utf16_units() {
    let rope = Rope::from_str("let s = \"🦀\";\n");
    let text = rope.slice(..);
    // The crab is one char here and two UTF-16 code units on the wire.
    let after_crab = 10;

    let position = char_to_position(text, after_crab);

    assert_eq!(position.line, 0);
    assert_eq!(position.character, 11, "nine ASCII chars, then two units for the crab");
    assert_eq!(position_to_char(text, position), Some(after_crab));
}

#[test]
fn a_column_is_converted_against_the_text_it_names() {
    let rope = Rope::from_str("let 🦀_count = 1;\n");
    let text = rope.slice(..);

    // "let " is four units and the crab is two, so unit 6 is char 5, the underscore.
    assert_eq!(column_in(text, pos(0, 6)), 6);
    assert_eq!(approximate_column(pos(0, 6)), 7, "the unconverted column is one too far");
}

#[test]
fn a_column_on_a_line_the_text_lacks_falls_back() {
    let rope = Rope::from_str("ab\n");
    assert_eq!(column_in(rope.slice(..), pos(9, 3)), 4);
}

#[test]
fn an_offset_past_the_end_names_the_end() {
    let rope = Rope::from_str("ab\n");
    let text = rope.slice(..);

    let position = char_to_position(text, 999);

    assert_eq!(position_to_char(text, position), Some(text.len_chars()));
}

#[test]
fn a_column_past_the_end_clamps_on_a_line_the_rope_ended_with_a_bare_cr() {
    let text = Rope::from_str("ab\rcd\n");

    let at = position_to_char(text.slice(..), Position { line: 0, character: 99 });

    assert_eq!(at, Some(2), "the end of `ab`, not the start of `cd`");
}
