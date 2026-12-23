//! Motions of a caret, the cursor of an editor without modes: it sits between characters, at a
//! range's head, and a selection is exactly the text between anchor and head.
//!
//! The motions beside this module are for a block cursor, which covers the last character
//! selected.

use keydo_stdx::rope::RopeSliceExt;
use ropey::RopeSlice;

use crate::chars::char_is_punctuation;
use crate::chars::char_is_whitespace;
use crate::graphemes::next_grapheme_boundary;
use crate::graphemes::prev_grapheme_boundary;
use crate::line_ending::line_end_char_index;
use crate::movement::Direction;
use crate::movement::Movement;
use crate::movement::vertical::visual_target;
use crate::selection::Range;
use crate::tui::widget::document::formatter::TextFormat;
use crate::tui::widget::document::text_annotation::TextAnnotations;

/// Where a caret can go without the layout of the text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum CaretMotion {
    /// One character left. Without extending, a selection collapses to its start instead.
    Left,
    /// One character right. Without extending, a selection collapses to its end instead.
    Right,
    /// The start of the word before the caret, or of the line before one is found.
    WordLeft,
    /// The end of the word after the caret, or of the line before one is found.
    WordRight,
    /// The line's first character that is not whitespace, or its first column from there.
    LineStart,
    /// The end of the line, before its line ending.
    LineEnd,
    BufferStart,
    BufferEnd,
}

/// Moves the caret of `range`, leaving the anchor where it is to extend.
pub fn move_caret(
    text: RopeSlice,
    range: Range,
    motion: CaretMotion,
    behaviour: Movement,
) -> Range {
    let collapses = behaviour == Movement::Move && !range.is_empty();
    let caret = range.head;
    let to = match motion {
        CaretMotion::Left if collapses => range.from(),
        CaretMotion::Right if collapses => range.to(),
        CaretMotion::Left => prev_grapheme_boundary(text, caret),
        CaretMotion::Right => next_grapheme_boundary(text, caret),
        CaretMotion::WordLeft => word_left(text, caret),
        CaretMotion::WordRight => word_right(text, caret),
        CaretMotion::LineStart => line_start(text, caret),
        CaretMotion::LineEnd => line_end_char_index(&text, text.char_to_line(caret)),
        CaretMotion::BufferStart => 0,
        CaretMotion::BufferEnd => text.len_chars(),
    };
    put(range, to, behaviour)
}

/// Moves the caret of `range` by `count` rows as drawn, keeping its column across shorter ones.
/// Past the first or last row it goes to that end of the text, when it was already on the row.
pub fn move_caret_vertically(
    text: RopeSlice,
    range: Range,
    dir: Direction,
    count: usize,
    behaviour: Movement,
    text_fmt: &TextFormat,
    annotations: &mut TextAnnotations,
) -> Range {
    let from = match (behaviour, dir) {
        (Movement::Extend, _) => range.head,
        (Movement::Move, Direction::Backward) => range.from(),
        (Movement::Move, Direction::Forward) => range.to(),
    };
    let kept = range.old_visual_position.filter(|_| from == range.head);
    let (to, sticky) = visual_target(text, (from, kept), dir, count, text_fmt, annotations);
    match dir {
        Direction::Backward if to >= from => put(range, 0, behaviour),
        Direction::Forward if to <= from => put(range, text.len_chars(), behaviour),
        _ => {
            let mut moved = put(range, to, behaviour);
            moved.old_visual_position = Some(sticky);
            moved
        }
    }
}

/// What deleting a word left of `caret` starts at: a run of whitespace goes on its own, and at the
/// start of a line only its break does.
pub fn delete_word_left(text: RopeSlice, caret: usize) -> usize {
    let line = text.char_to_line(caret);
    let start = text.line_to_char(line);
    if caret == start {
        return prev_grapheme_boundary(text, caret);
    }
    let blank = skip_back(text, caret, start, is_blank);
    if caret - blank > 1 { blank } else { word_left(text, caret) }
}

/// What deleting a word right of `caret` ends at: a run of whitespace goes on its own, and at the
/// end of a line its break goes with the next line's indentation.
pub fn delete_word_right(text: RopeSlice, caret: usize) -> usize {
    let line = text.char_to_line(caret);
    let end = line_end_char_index(&text, line);
    if caret >= end {
        let next = next_grapheme_boundary(text, caret);
        let next_end = line_end_char_index(&text, text.char_to_line(next));
        return skip(text, next, next_end, is_blank);
    }
    let blank = skip(text, caret, end, is_blank);
    if blank - caret > 1 { blank } else { word_right(text, caret) }
}

fn put(range: Range, to: usize, behaviour: Movement) -> Range {
    match behaviour {
        Movement::Move => Range::point(to),
        Movement::Extend => Range::new(range.anchor, to),
    }
}

fn line_start(text: RopeSlice, caret: usize) -> usize {
    let line = text.char_to_line(caret);
    let start = text.line_to_char(line);
    let first = text.line(line).first_non_whitespace_char().map_or(start, |first| start + first);
    if caret == first { start } else { first }
}

fn word_left(text: RopeSlice, caret: usize) -> usize {
    let mut line = text.char_to_line(caret);
    let mut from = caret;
    if caret == text.line_to_char(line) {
        if line == 0 {
            return 0;
        }
        line -= 1;
        from = line_end_char_index(&text, line);
    }
    let start = text.line_to_char(line);
    let end = skip_back(text, from, start, is_blank);
    if end == start {
        return start;
    }
    let class = is_separator(text.char(prev_grapheme_boundary(text, end)));
    skip_back(text, end, start, |ch| !is_blank(ch) && is_separator(ch) == class)
}

fn word_right(text: RopeSlice, caret: usize) -> usize {
    let mut line = text.char_to_line(caret);
    let mut from = caret;
    if caret >= line_end_char_index(&text, line) {
        if line + 1 >= text.len_lines() {
            return text.len_chars();
        }
        line += 1;
        from = text.line_to_char(line);
    }
    let end = line_end_char_index(&text, line);
    let start = skip(text, from, end, is_blank);
    if start == end {
        return end;
    }
    let class = is_separator(text.char(start));
    skip(text, start, end, |ch| !is_blank(ch) && is_separator(ch) == class)
}

/// The end of the run of characters from `at` that `fits`, up to `end`. A character is taken whole,
/// as its first `char` fits.
fn skip(text: RopeSlice, mut at: usize, end: usize, fits: impl Fn(char) -> bool) -> usize {
    while at < end && fits(text.char(at)) {
        at = next_grapheme_boundary(text, at);
    }
    at
}

/// [`skip`], back from `at` to `start`.
fn skip_back(text: RopeSlice, mut at: usize, start: usize, fits: impl Fn(char) -> bool) -> usize {
    while at > start {
        let before = prev_grapheme_boundary(text, at);
        if !fits(text.char(before)) {
            break;
        }
        at = before;
    }
    at
}

fn is_blank(ch: char) -> bool {
    char_is_whitespace(ch)
}

/// Whether `ch` is a word of its own kind, as an operator is beside a name.
fn is_separator(ch: char) -> bool {
    ch != '_' && char_is_punctuation(ch)
}

#[cfg(test)]
mod tests;
