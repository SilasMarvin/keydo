use ropey::Rope;

use super::*;

fn rope(s: &str) -> Rope {
    Rope::from_str(s)
}

#[test]
fn toggle_case_flips_letters_and_passes_through_others() {
    assert_eq!(toggle_case(rope("a").slice(..)), "A");
    assert_eq!(toggle_case(rope("A").slice(..)), "a");
    assert_eq!(toggle_case(rope("Hello, World!").slice(..)), "hELLO, wORLD!");
    assert_eq!(toggle_case(rope("123 _-+=.,").slice(..)), "123 _-+=.,");
}

#[test]
fn toggle_case_expands_unicode_uppercase() {
    // `ß` uppercases to "SS" — Rust's `to_uppercase()` is a 1->2 mapping,
    // and we extend the tendril with every emitted char.
    assert_eq!(toggle_case(rope("ß").slice(..)), "SS");
    assert_eq!(toggle_case(rope("SS").slice(..)), "ss");
}

#[test]
fn toggle_case_empty_slice_is_empty() {
    assert_eq!(toggle_case(rope("").slice(..)), "");
}

#[test]
fn to_uppercase_uppercases_every_letter() {
    assert_eq!(to_uppercase(rope("hello, world!").slice(..)), "HELLO, WORLD!");
    assert_eq!(to_uppercase(rope("123 _-+=.,").slice(..)), "123 _-+=.,");
}

#[test]
fn to_uppercase_expands_unicode_mappings() {
    // `ß` -> "SS"
    assert_eq!(to_uppercase(rope("straße").slice(..)), "STRASSE");
}

#[test]
fn to_uppercase_empty_slice_is_empty() {
    assert_eq!(to_uppercase(rope("").slice(..)), "");
}

#[test]
fn to_lowercase_lowercases_every_letter() {
    assert_eq!(to_lowercase(rope("HELLO, World!").slice(..)), "hello, world!");
    assert_eq!(to_lowercase(rope("123 _-+=.,").slice(..)), "123 _-+=.,");
}

#[test]
fn to_lowercase_empty_slice_is_empty() {
    assert_eq!(to_lowercase(rope("").slice(..)), "");
}

#[test]
fn multi_chunk_rope_applies_transformation_across_chunks() {
    // A rope of many short lines exercises the chunk iteration path
    // (each line is its own chunk in ropey).
    let text: String = (0..50).map(|i| format!("Line {i}\n")).collect();
    let rope = Rope::from_str(&text);
    let slice = rope.slice(..);
    let expected = text.to_uppercase();
    assert_eq!(to_uppercase(slice).as_str(), expected.as_str());
}
