use ropey::Rope;

use super::*;

fn rope(s: &str) -> Rope {
    Rope::from_str(s)
}

#[test]
fn smart_case_is_insensitive_until_uppercase() {
    let r = rope("foo FOO Foo");
    let slice = r.slice(..);
    let re = build_regex("foo").unwrap();
    assert_eq!(count_and_index(&re, slice, 0).0, 3, "lowercase matches all cases");

    let re = build_regex("FOO").unwrap();
    assert_eq!(count_and_index(&re, slice, 0).0, 1, "uppercase is case-sensitive");
}

#[test]
fn next_wraps_around() {
    let r = rope("a_x_a_x");
    let slice = r.slice(..);
    let re = build_regex("x").unwrap();
    // From char 0: first x at index 2.
    assert_eq!(next_match(&re, slice, 0), Some(2..3));
    // From just past the second x (index 7): wraps to the first x.
    assert_eq!(next_match(&re, slice, 7), Some(2..3));
}

#[test]
fn prev_wraps_around() {
    let r = rope("a_x_a_x");
    let slice = r.slice(..);
    let re = build_regex("x").unwrap();
    // Before char 6: the x at index 2.
    assert_eq!(prev_match(&re, slice, 6), Some(2..3));
    // Before char 0: wraps to the last x at index 6.
    assert_eq!(prev_match(&re, slice, 0), Some(6..7));
}

#[test]
fn advancing_match_steps_past_zero_width_match() {
    let r = rope("aaa");
    let slice = r.slice(..);
    // `x*` matches empty everywhere; a plain next_match would stall at `from`.
    let re = build_regex("x*").unwrap();
    assert_eq!(next_match(&re, slice, 1), Some(1..1), "next_match alone re-finds the spot");
    assert_eq!(
        advancing_match(&re, slice, 1, Direction::Forward),
        Some(2..2),
        "forward advances past the zero-width match at the cursor"
    );
    assert_eq!(
        advancing_match(&re, slice, 1, Direction::Backward),
        Some(0..0),
        "backward advances past it too"
    );
    // A non-empty match at `from` is real progress and is kept as-is.
    let re = build_regex("a").unwrap();
    assert_eq!(advancing_match(&re, slice, 0, Direction::Forward), Some(0..1));
}

#[test]
fn invalid_and_empty_patterns_yield_none() {
    assert!(build_regex("").is_none());
    assert!(build_regex("(unclosed").is_none());
}
