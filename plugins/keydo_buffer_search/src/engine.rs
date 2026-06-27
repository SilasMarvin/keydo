//! Pure search engine: build a smart-case regex and find matches over a rope.
//!
//! Matching runs directly over the rope via `regex-cursor` (the same engine
//! Helix uses) — no rope-to-string allocation. All offsets returned are **char**
//! indices, ready to drop into a `Selection`.

use std::ops::Range;

use keydo_stdx::rope::Config as SyntaxConfig;
use keydo_stdx::rope::Regex;
use keydo_stdx::rope::RegexBuilder;
use keydo_stdx::rope::RopeSliceExt;
use ropey::RopeSlice;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Direction {
    Forward,
    Backward,
}

impl Direction {
    pub fn reverse(self) -> Self {
        match self {
            Direction::Forward => Direction::Backward,
            Direction::Backward => Direction::Forward,
        }
    }
}

/// Compile a pattern with Helix's smart-case rule: case-insensitive unless the
/// pattern contains an uppercase character. Returns `None` for an empty or
/// invalid pattern (the caller treats both as "don't move").
pub fn build_regex(pattern: &str) -> Option<Regex> {
    if pattern.is_empty() {
        return None;
    }
    let smart_case = !pattern.chars().any(|c| c.is_uppercase());
    RegexBuilder::new().syntax(SyntaxConfig::new().case_insensitive(smart_case)).build(pattern).ok()
}

fn to_char_range(slice: RopeSlice, byte_range: Range<usize>) -> Range<usize> {
    slice.byte_to_char(byte_range.start)..slice.byte_to_char(byte_range.end)
}

/// First match at or after `from_char`, wrapping around to the start of the
/// buffer if there is none ahead.
pub fn next_match(re: &Regex, slice: RopeSlice, from_char: usize) -> Option<Range<usize>> {
    let from_byte = slice.char_to_byte(from_char.min(slice.len_chars()));
    let len = slice.len_bytes();
    re.find(slice.regex_input_at_bytes(from_byte..len))
        .or_else(|| re.find(slice.regex_input_at_bytes(0..len)))
        .map(|m| to_char_range(slice, m.range()))
}

/// Last match ending at or before `from_char`, wrapping around to the last
/// match in the buffer if there is none behind.
pub fn prev_match(re: &Regex, slice: RopeSlice, from_char: usize) -> Option<Range<usize>> {
    let from_byte = slice.char_to_byte(from_char.min(slice.len_chars()));
    let len = slice.len_bytes();
    re.find_iter(slice.regex_input_at_bytes(0..from_byte))
        .last()
        .or_else(|| re.find_iter(slice.regex_input_at_bytes(0..len)).last())
        .map(|m| to_char_range(slice, m.range()))
}

/// Next match strictly making progress from `from` in `direction`, with wrap —
/// what `n`/`N` use. A zero-width match sitting exactly at `from` (reachable
/// with patterns like `x*` or `^`) would otherwise be re-found on every press
/// and stall the cursor in place, so we step one position past it and search
/// again.
pub fn advancing_match(
    re: &Regex,
    slice: RopeSlice,
    from: usize,
    direction: Direction,
) -> Option<Range<usize>> {
    let find = |from| match direction {
        Direction::Forward => next_match(re, slice, from),
        Direction::Backward => prev_match(re, slice, from),
    };
    let hit = find(from);
    if hit.as_ref().is_some_and(|r| r.is_empty() && r.start == from) {
        let stepped = match direction {
            Direction::Forward => Some(from + 1),
            Direction::Backward => from.checked_sub(1),
        };
        if let Some(p) = stepped {
            return find(p).or(hit);
        }
    }
    hit
}

/// Total match count and the 1-based index of the match starting at
/// `current_start_char`, for the `[i/n]` prompt readout. `0` index means the
/// current match wasn't found in the set (shouldn't happen in practice).
pub fn count_and_index(re: &Regex, slice: RopeSlice, current_start_char: usize) -> (usize, usize) {
    let mut total = 0;
    let mut index = 0;
    for m in re.find_iter(slice.regex_input()) {
        total += 1;
        if slice.byte_to_char(m.start()) == current_start_char {
            index = total;
        }
    }
    (total, index)
}

#[cfg(test)]
mod tests {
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
}
