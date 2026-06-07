//! Pure movement functions operating on `(RopeSlice, Range)`.
//!
//! These are the building blocks for editor movement commands. They are kept
//! free of any widget or buffer state so they can be unit tested against
//! plain rope fixtures. The word-motion logic is ported from helix-core.

use keydo_stdx::rope::RopeSliceExt;
use ropey::RopeSlice;
use ropey::iter::Chars;

use crate::chars::CharCategory;
use crate::chars::categorize_char;
use crate::chars::char_is_line_ending;
use crate::graphemes::next_grapheme_boundary;
use crate::graphemes::nth_next_grapheme_boundary;
use crate::graphemes::nth_prev_grapheme_boundary;
use crate::graphemes::prev_grapheme_boundary;
use crate::line_ending;
use crate::selection::Range;

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum Direction {
    Forward,
    Backward,
}

#[derive(Copy, Clone, PartialEq, Eq)]
pub enum Movement {
    Extend,
    Move,
}

pub fn move_horizontally(
    slice: RopeSlice,
    range: Range,
    dir: Direction,
    count: usize,
    behaviour: Movement,
) -> Range {
    let pos = range.cursor(slice);

    let new_pos = match dir {
        Direction::Forward => nth_next_grapheme_boundary(slice, pos, count),
        Direction::Backward => nth_prev_grapheme_boundary(slice, pos, count),
    };

    range.put_cursor(slice, new_pos, behaviour == Movement::Extend)
}

pub fn move_vertically(
    slice: RopeSlice,
    range: Range,
    dir: Direction,
    count: usize,
    behaviour: Movement,
) -> Range {
    if count == 0 {
        return range;
    }

    let cursor = range.cursor(slice);
    let line = slice.char_to_line(cursor);
    let last_line = slice.len_lines().saturating_sub(1);

    let target_line = match dir {
        Direction::Backward => line.saturating_sub(count),
        Direction::Forward => line.saturating_add(count).min(last_line),
    };

    let col = cursor - slice.line_to_char(line);
    let target_start = slice.line_to_char(target_line);
    let target_end = line_ending::line_end_char_index(&slice, target_line);
    let target_len = target_end.saturating_sub(target_start);
    let target_cursor = target_start + col.min(target_len);

    range.put_cursor(slice, target_cursor, behaviour == Movement::Extend)
}

pub fn move_next_word_start(slice: RopeSlice, range: Range, count: usize) -> Range {
    word_move(slice, range, count, WordMotionTarget::NextWordStart)
}

pub fn move_next_word_end(slice: RopeSlice, range: Range, count: usize) -> Range {
    word_move(slice, range, count, WordMotionTarget::NextWordEnd)
}

pub fn move_prev_word_start(slice: RopeSlice, range: Range, count: usize) -> Range {
    word_move(slice, range, count, WordMotionTarget::PrevWordStart)
}

pub fn move_prev_word_end(slice: RopeSlice, range: Range, count: usize) -> Range {
    word_move(slice, range, count, WordMotionTarget::PrevWordEnd)
}

pub fn move_next_long_word_start(slice: RopeSlice, range: Range, count: usize) -> Range {
    word_move(slice, range, count, WordMotionTarget::NextLongWordStart)
}

pub fn move_next_long_word_end(slice: RopeSlice, range: Range, count: usize) -> Range {
    word_move(slice, range, count, WordMotionTarget::NextLongWordEnd)
}

pub fn move_prev_long_word_start(slice: RopeSlice, range: Range, count: usize) -> Range {
    word_move(slice, range, count, WordMotionTarget::PrevLongWordStart)
}

pub fn move_prev_long_word_end(slice: RopeSlice, range: Range, count: usize) -> Range {
    word_move(slice, range, count, WordMotionTarget::PrevLongWordEnd)
}

/// Move the cursor to the first column of the line it is on.
pub fn goto_line_start(slice: RopeSlice, range: Range, behaviour: Movement) -> Range {
    let line = range.cursor_line(slice);
    let pos = slice.line_to_char(line);
    range.put_cursor(slice, pos, behaviour == Movement::Extend)
}

/// Move the cursor to the last grapheme of the line it is on (before the
/// line ending).
pub fn goto_line_end(slice: RopeSlice, range: Range, behaviour: Movement) -> Range {
    let line = range.cursor_line(slice);
    let line_start = slice.line_to_char(line);
    let pos = prev_grapheme_boundary(slice, line_ending::line_end_char_index(&slice, line))
        .max(line_start);
    range.put_cursor(slice, pos, behaviour == Movement::Extend)
}

/// Move the cursor to the first non-whitespace grapheme of the line it is on.
pub fn goto_first_nonwhitespace(slice: RopeSlice, range: Range, behaviour: Movement) -> Range {
    let line = range.cursor_line(slice);
    let line_start = slice.line_to_char(line);
    let pos = match slice.line(line).first_non_whitespace_char() {
        Some(offset) => line_start + offset,
        None => line_start,
    };
    range.put_cursor(slice, pos, behaviour == Movement::Extend)
}

/// Move the cursor to the start of the document.
pub fn goto_file_start(slice: RopeSlice, range: Range, behaviour: Movement) -> Range {
    range.put_cursor(slice, 0, behaviour == Movement::Extend)
}

/// Move the cursor to the start of the last (non-blank) line of the document.
pub fn goto_last_line(slice: RopeSlice, range: Range, behaviour: Movement) -> Range {
    let line_idx = if slice.line(slice.len_lines() - 1).len_chars() == 0 {
        // If the last line is blank, don't jump to it.
        slice.len_lines().saturating_sub(2)
    } else {
        slice.len_lines() - 1
    };
    let pos = slice.line_to_char(line_idx);
    range.put_cursor(slice, pos, behaviour == Movement::Extend)
}

/// Select the full line(s) the range covers, line ending included. If the
/// range already covers exactly those lines, extend it by one more line.
pub fn extend_line_below(slice: RopeSlice, range: Range) -> Range {
    let (start_line, end_line) = range.line_range(slice);
    let start = slice.line_to_char(start_line);
    let mut end = slice.line_to_char((end_line + 1).min(slice.len_lines()));

    if range.from() == start && range.to() == end {
        end = slice.line_to_char((end_line + 2).min(slice.len_lines()));
    }

    Range::new(start, end)
}

/// Collapse the range to a point at its block cursor.
pub fn collapse_selection(slice: RopeSlice, range: Range) -> Range {
    Range::point(range.cursor(slice))
}

fn word_move(slice: RopeSlice, range: Range, count: usize, target: WordMotionTarget) -> Range {
    let is_prev = matches!(
        target,
        WordMotionTarget::PrevWordStart
            | WordMotionTarget::PrevLongWordStart
            | WordMotionTarget::PrevWordEnd
            | WordMotionTarget::PrevLongWordEnd
    );

    // Special-case early-out.
    if (is_prev && range.head == 0) || (!is_prev && range.head == slice.len_chars()) {
        return range;
    }

    // Prepare the range appropriately based on the target movement
    // direction.  This is addressing two things at once:
    //
    //   1. Block-cursor semantics.
    //   2. The anchor position being irrelevant to the output result.
    #[allow(clippy::collapsible_else_if)] // Makes the structure clearer in this case.
    let start_range = if is_prev {
        if range.anchor < range.head {
            Range::new(range.head, prev_grapheme_boundary(slice, range.head))
        } else {
            Range::new(next_grapheme_boundary(slice, range.head), range.head)
        }
    } else {
        if range.anchor < range.head {
            Range::new(prev_grapheme_boundary(slice, range.head), range.head)
        } else {
            Range::new(range.head, next_grapheme_boundary(slice, range.head))
        }
    };

    // Do the main work.
    let mut range = start_range;
    for _ in 0..count {
        let next_range = slice.chars_at(range.head).range_to_target(target, range);
        if range == next_range {
            break;
        }
        range = next_range;
    }
    range
}

/// Possible targets of a word motion
#[derive(Copy, Clone, Debug)]
pub enum WordMotionTarget {
    NextWordStart,
    NextWordEnd,
    PrevWordStart,
    PrevWordEnd,
    // A "Long word" (also known as a WORD in Vim/Kakoune) is strictly
    // delimited by whitespace, and can consist of punctuation as well
    // as alphanumerics.
    NextLongWordStart,
    NextLongWordEnd,
    PrevLongWordStart,
    PrevLongWordEnd,
}

pub trait CharHelpers {
    fn range_to_target(&mut self, target: WordMotionTarget, origin: Range) -> Range;
}

impl CharHelpers for Chars<'_> {
    /// Note: this only changes the anchor of the range if the head is effectively
    /// starting on a boundary (either directly or after skipping newline characters).
    /// Any other changes to the anchor should be handled by the calling code.
    fn range_to_target(&mut self, target: WordMotionTarget, origin: Range) -> Range {
        let is_prev = matches!(
            target,
            WordMotionTarget::PrevWordStart
                | WordMotionTarget::PrevLongWordStart
                | WordMotionTarget::PrevWordEnd
                | WordMotionTarget::PrevLongWordEnd
        );

        // Reverse the iterator if needed for the motion direction.
        if is_prev {
            self.reverse();
        }

        // Function to advance index in the appropriate motion direction.
        let advance: &dyn Fn(&mut usize) =
            if is_prev { &|idx| *idx = idx.saturating_sub(1) } else { &|idx| *idx += 1 };

        // Initialize state variables.
        let mut anchor = origin.anchor;
        let mut head = origin.head;
        let mut prev_ch = {
            let ch = self.prev();
            if ch.is_some() {
                self.next();
            }
            ch
        };

        // Skip any initial newline characters.
        while let Some(ch) = self.next() {
            if char_is_line_ending(ch) {
                prev_ch = Some(ch);
                advance(&mut head);
            } else {
                self.prev();
                break;
            }
        }
        if prev_ch.map(char_is_line_ending).unwrap_or(false) {
            anchor = head;
        }

        // Find our target position(s).
        let head_start = head;
        #[allow(clippy::while_let_on_iterator)] // Clippy's suggestion to fix doesn't work here.
        while let Some(next_ch) = self.next() {
            if prev_ch.is_none() || reached_target(target, prev_ch.unwrap(), next_ch) {
                if head == head_start {
                    anchor = head;
                } else {
                    break;
                }
            }
            prev_ch = Some(next_ch);
            advance(&mut head);
        }

        // Un-reverse the iterator if needed.
        if is_prev {
            self.reverse();
        }

        Range::new(anchor, head)
    }
}

fn is_word_boundary(a: char, b: char) -> bool {
    categorize_char(a) != categorize_char(b)
}

fn is_long_word_boundary(a: char, b: char) -> bool {
    match (categorize_char(a), categorize_char(b)) {
        (CharCategory::Word, CharCategory::Punctuation)
        | (CharCategory::Punctuation, CharCategory::Word) => false,
        (a, b) if a != b => true,
        _ => false,
    }
}

fn reached_target(target: WordMotionTarget, prev_ch: char, next_ch: char) -> bool {
    match target {
        WordMotionTarget::NextWordStart | WordMotionTarget::PrevWordEnd => {
            is_word_boundary(prev_ch, next_ch)
                && (char_is_line_ending(next_ch) || !next_ch.is_whitespace())
        }
        WordMotionTarget::NextWordEnd | WordMotionTarget::PrevWordStart => {
            is_word_boundary(prev_ch, next_ch)
                && (!prev_ch.is_whitespace() || char_is_line_ending(next_ch))
        }
        WordMotionTarget::NextLongWordStart | WordMotionTarget::PrevLongWordEnd => {
            is_long_word_boundary(prev_ch, next_ch)
                && (char_is_line_ending(next_ch) || !next_ch.is_whitespace())
        }
        WordMotionTarget::NextLongWordEnd | WordMotionTarget::PrevLongWordStart => {
            is_long_word_boundary(prev_ch, next_ch)
                && (!prev_ch.is_whitespace() || char_is_line_ending(next_ch))
        }
    }
}

#[cfg(test)]
mod tests {
    use ropey::Rope;

    use super::*;

    #[test]
    fn horizontal_moves_by_grapheme() {
        // "e\u{0301}" is two chars (e + combining acute) but one grapheme.
        let rope = Rope::from("ae\u{0301}b");
        let slice = rope.slice(..);

        let range = Range::point(0);
        let range = move_horizontally(slice, range, Direction::Forward, 1, Movement::Move);
        assert_eq!(range.head, 1);
        let range = move_horizontally(slice, range, Direction::Forward, 1, Movement::Move);
        assert_eq!(range.head, 3);
        let range = move_horizontally(slice, range, Direction::Backward, 1, Movement::Move);
        assert_eq!(range.head, 1);
    }

    #[test]
    fn horizontal_move_clamps_at_bounds() {
        let rope = Rope::from("ab");
        let slice = rope.slice(..);

        let range =
            move_horizontally(slice, Range::point(0), Direction::Backward, 5, Movement::Move);
        assert_eq!(range.head, 0);
        let range =
            move_horizontally(slice, Range::point(0), Direction::Forward, 5, Movement::Move);
        assert_eq!(range.head, 2);
    }

    #[test]
    fn vertical_move_clamps_column_to_shorter_line() {
        let rope = Rope::from("hello\nhi\nworld\n");
        let slice = rope.slice(..);

        // Start on the second 'l' (col 3) of "hello".
        let range = Range::point(3);
        let range = move_vertically(slice, range, Direction::Forward, 1, Movement::Move);
        // "hi" is shorter; clamp to its end.
        assert_eq!(range.cursor(slice), slice.line_to_char(1) + 2);
        let range = move_vertically(slice, range, Direction::Forward, 1, Movement::Move);
        assert_eq!(slice.char_to_line(range.cursor(slice)), 2);
    }

    #[test]
    fn vertical_move_clamps_at_last_line() {
        let rope = Rope::from("one\ntwo");
        let slice = rope.slice(..);

        let range = move_vertically(slice, Range::point(0), Direction::Forward, 10, Movement::Move);
        assert_eq!(slice.char_to_line(range.cursor(slice)), 1);
    }

    #[test]
    fn next_word_start_selects_word_and_trailing_whitespace() {
        let rope = Rope::from("Hello world");
        let slice = rope.slice(..);

        let range = move_next_word_start(slice, Range::point(0), 1);
        // Selects "Hello " with the head at the start of "world".
        assert_eq!((range.anchor, range.head), (0, 6));
        assert_eq!(range.cursor(slice), 5);
    }

    #[test]
    fn next_word_start_stops_at_punctuation() {
        let rope = Rope::from("foo.bar");
        let slice = rope.slice(..);

        let range = move_next_word_start(slice, Range::point(0), 1);
        assert_eq!((range.anchor, range.head), (0, 3));
    }

    #[test]
    fn next_long_word_start_skips_punctuation() {
        let rope = Rope::from("foo.bar baz");
        let slice = rope.slice(..);

        let range = move_next_long_word_start(slice, Range::point(0), 1);
        assert_eq!((range.anchor, range.head), (0, 8));
    }

    #[test]
    fn next_word_end_selects_to_word_end() {
        let rope = Rope::from("Hello world");
        let slice = rope.slice(..);

        let range = move_next_word_end(slice, Range::point(0), 1);
        assert_eq!((range.anchor, range.head), (0, 5));
        assert_eq!(range.cursor(slice), 4);

        let range = move_next_word_end(slice, range, 1);
        assert_eq!(range.head, 11);
    }

    #[test]
    fn prev_word_start_selects_backwards() {
        let rope = Rope::from("Hello world");
        let slice = rope.slice(..);

        // Cursor on 'w' of "world".
        let range = move_prev_word_start(slice, Range::point(6), 1);
        assert_eq!(range.head, 0);
        assert!(range.anchor > range.head);
        assert_eq!(range.cursor(slice), 0);
    }

    #[test]
    fn word_motion_with_count_applies_repeatedly() {
        let rope = Rope::from("one two three four");
        let slice = rope.slice(..);

        let range = move_next_word_start(slice, Range::point(0), 3);
        // Head lands at the start of "four".
        assert_eq!(range.head, 14);
    }

    #[test]
    fn word_motion_clamps_at_document_end() {
        let rope = Rope::from("one two");
        let slice = rope.slice(..);

        let range = move_next_word_start(slice, Range::point(0), 10);
        assert_eq!(range.head, slice.len_chars());
    }

    #[test]
    fn word_motion_across_newlines() {
        let rope = Rope::from("one\ntwo");
        let slice = rope.slice(..);

        // First `w` stops before the line ending (helix semantics)...
        let range = move_next_word_start(slice, Range::point(0), 1);
        assert_eq!(range.head, 3);
        // ...and the next one skips the newline and selects "two".
        let range = move_next_word_start(slice, range, 1);
        assert_eq!((range.anchor, range.head), (4, 7));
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
    fn extend_line_below_selects_full_line_then_grows() {
        let rope = Rope::from("one\ntwo\nthree\n");
        let slice = rope.slice(..);

        let range = extend_line_below(slice, Range::point(1));
        assert_eq!((range.from(), range.to()), (0, 4));

        // Repeating extends one line further.
        let range = extend_line_below(slice, range);
        assert_eq!((range.from(), range.to()), (0, 8));
    }

    #[test]
    fn collapse_selection_returns_point_at_cursor() {
        let rope = Rope::from("Hello world");
        let slice = rope.slice(..);

        let range = move_next_word_start(slice, Range::point(0), 1);
        let collapsed = collapse_selection(slice, range);
        assert!(collapsed.is_empty());
        assert_eq!(collapsed.head, range.cursor(slice));
    }
}
