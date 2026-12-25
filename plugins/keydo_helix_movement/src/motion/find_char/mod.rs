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
mod tests;
