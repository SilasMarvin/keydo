//! Motions to a character on any line (`f`, `t`, `F` and `T`), ported from helix-core.

use keydo_core::graphemes::next_grapheme_boundary;
use keydo_core::movement::Direction;
use keydo_core::movement::Movement;
use keydo_core::selection::Range;
use ropey::RopeSlice;

/// Move to the `n`th next occurrence of `ch`, landing on it.
pub fn find_next_char(
    slice: RopeSlice,
    range: Range,
    ch: char,
    n: usize,
    behaviour: Movement,
) -> Range {
    find_char(slice, range, ch, n, true, Direction::Forward, behaviour)
}

/// Move to the `n`th previous occurrence of `ch`, landing on it.
pub fn find_prev_char(
    slice: RopeSlice,
    range: Range,
    ch: char,
    n: usize,
    behaviour: Movement,
) -> Range {
    find_char(slice, range, ch, n, true, Direction::Backward, behaviour)
}

/// Move to just before the `n`th next occurrence of `ch`.
pub fn find_till_char(
    slice: RopeSlice,
    range: Range,
    ch: char,
    n: usize,
    behaviour: Movement,
) -> Range {
    find_char(slice, range, ch, n, false, Direction::Forward, behaviour)
}

/// Move to just after the `n`th previous occurrence of `ch`.
pub fn till_prev_char(
    slice: RopeSlice,
    range: Range,
    ch: char,
    n: usize,
    behaviour: Movement,
) -> Range {
    find_char(slice, range, ch, n, false, Direction::Backward, behaviour)
}

/// Char index of the `n`th occurrence of `ch` searching from `start`: at or
/// after `start` when forward, strictly before `start` when backward. `n`
/// counts from 1. Returns `None` if fewer than `n` occurrences exist or
/// `start` is past the end. Not line-restricted — newlines match like any
/// other char, matching helix's `find_nth_char`.
fn find_nth_char(
    slice: RopeSlice,
    ch: char,
    start: usize,
    n: usize,
    direction: Direction,
) -> Option<usize> {
    if n == 0 || start > slice.len_chars() {
        return None;
    }
    let mut remaining = n;
    match direction {
        Direction::Forward => {
            for (offset, c) in slice.chars_at(start).enumerate() {
                if c == ch {
                    remaining -= 1;
                    if remaining == 0 {
                        return Some(start + offset);
                    }
                }
            }
            None
        }
        Direction::Backward => {
            let mut idx = start;
            let mut chars = slice.chars_at(start);
            while let Some(c) = chars.prev() {
                idx -= 1;
                if c == ch {
                    remaining -= 1;
                    if remaining == 0 {
                        return Some(idx);
                    }
                }
            }
            None
        }
    }
}

/// Move the cursor to the `n`th occurrence of `ch` from the cursor. `inclusive`
/// lands on the char (`f`/`F`); otherwise one short of it (`t`/`T`). Ported
/// from helix's `find_char`: selection-first, so a plain [`Movement::Move`]
/// collapses to a point at the old cursor and extends to the target. No-op when
/// the char is not found.
fn find_char(
    slice: RopeSlice,
    range: Range,
    ch: char,
    n: usize,
    inclusive: bool,
    direction: Direction,
    behaviour: Movement,
) -> Range {
    let anchor = range.cursor(slice);
    let head = next_grapheme_boundary(slice, anchor);
    // Offsets mirror helix exactly: forward searches start one grapheme past
    // the cursor (two for till, so a repeated `t` advances); backward searches
    // start at the cursor (one before for till).
    let start = match (inclusive, direction) {
        (true, Direction::Forward) => head,
        (true, Direction::Backward) => anchor,
        (false, Direction::Forward) => head + 1,
        (false, Direction::Backward) => anchor.saturating_sub(1),
    };
    let Some(found) = find_nth_char(slice, ch, start, n, direction) else {
        return range;
    };
    let pos = match (inclusive, direction) {
        (true, _) => found,
        (false, Direction::Forward) => found - 1,
        (false, Direction::Backward) => found + 1,
    };
    let base = match behaviour {
        Movement::Move => Range::point(anchor),
        Movement::Extend => range,
    };
    base.put_cursor(slice, pos, true)
}

#[cfg(test)]
mod tests {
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
}
