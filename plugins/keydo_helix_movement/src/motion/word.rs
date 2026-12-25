//! Motions by word, ported from helix-core.
//!
//! A word is a run of word characters or of punctuation. A long word is a run of anything but
//! whitespace.

use keydo_core::chars::CharCategory;
use keydo_core::chars::categorize_char;
use keydo_core::chars::char_is_line_ending;
use keydo_core::graphemes::next_grapheme_boundary;
use keydo_core::graphemes::prev_grapheme_boundary;
use keydo_core::movement::Movement;
use keydo_core::selection::Range;
use ropey::RopeSlice;
use ropey::iter::Chars;

/// Select up to the start of the `count`th next word.
pub fn move_next_word_start(
    slice: RopeSlice,
    range: Range,
    count: usize,
    behaviour: Movement,
) -> Range {
    word_motion(slice, range, count, behaviour, WordMotionTarget::NextWordStart)
}

/// Select up to the end of the `count`th next word.
pub fn move_next_word_end(
    slice: RopeSlice,
    range: Range,
    count: usize,
    behaviour: Movement,
) -> Range {
    word_motion(slice, range, count, behaviour, WordMotionTarget::NextWordEnd)
}

/// Select back to the start of the `count`th previous word.
pub fn move_prev_word_start(
    slice: RopeSlice,
    range: Range,
    count: usize,
    behaviour: Movement,
) -> Range {
    word_motion(slice, range, count, behaviour, WordMotionTarget::PrevWordStart)
}

/// Select back to the end of the `count`th previous word.
pub fn move_prev_word_end(
    slice: RopeSlice,
    range: Range,
    count: usize,
    behaviour: Movement,
) -> Range {
    word_motion(slice, range, count, behaviour, WordMotionTarget::PrevWordEnd)
}

/// Select up to the start of the `count`th next long word.
pub fn move_next_long_word_start(
    slice: RopeSlice,
    range: Range,
    count: usize,
    behaviour: Movement,
) -> Range {
    word_motion(slice, range, count, behaviour, WordMotionTarget::NextLongWordStart)
}

/// Select up to the end of the `count`th next long word.
pub fn move_next_long_word_end(
    slice: RopeSlice,
    range: Range,
    count: usize,
    behaviour: Movement,
) -> Range {
    word_motion(slice, range, count, behaviour, WordMotionTarget::NextLongWordEnd)
}

/// Select back to the start of the `count`th previous long word.
pub fn move_prev_long_word_start(
    slice: RopeSlice,
    range: Range,
    count: usize,
    behaviour: Movement,
) -> Range {
    word_motion(slice, range, count, behaviour, WordMotionTarget::PrevLongWordStart)
}

/// Select back to the end of the `count`th previous long word.
pub fn move_prev_long_word_end(
    slice: RopeSlice,
    range: Range,
    count: usize,
    behaviour: Movement,
) -> Range {
    word_motion(slice, range, count, behaviour, WordMotionTarget::PrevLongWordEnd)
}

/// With [`Movement::Extend`] only the head goes where the motion's cursor does.
fn word_motion(
    slice: RopeSlice,
    range: Range,
    count: usize,
    behaviour: Movement,
    target: WordMotionTarget,
) -> Range {
    let moved = word_move(slice, range, count, target);
    match behaviour {
        Movement::Move => moved,
        Movement::Extend => range.put_cursor(slice, moved.cursor(slice), true),
    }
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
enum WordMotionTarget {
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

trait CharHelpers {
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
}
