//! Between LSP positions and char offsets.
//!
//! LSP counts columns in UTF-16 code units by default; keydo counts characters. The
//! conversion is therefore not `line[..col].len()` and cannot be skipped for ASCII-looking
//! files — one emoji in a comment shifts every column after it on that line. Servers can
//! negotiate `utf-8` via `positionEncoding`, which we do not request, so this stays UTF-16.

use ropey::RopeSlice;
use serde::Deserialize;
use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Position {
    pub line: usize,
    /// Offset within the line in UTF-16 code units.
    pub character: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Range {
    pub start: Position,
    pub end: Position,
}

/// The char offset of `pos`, or `None` if the line does not exist — a stale position from a
/// server that has not seen the latest edit. A column past the end of its line clamps to the
/// line end rather than spilling onto the next one.
pub fn position_to_char(text: RopeSlice, pos: Position) -> Option<usize> {
    if pos.line >= text.len_lines() {
        return None;
    }
    let line_start = text.line_to_char(pos.line);
    let column = pos.character.min(text.line(pos.line).len_utf16_cu());
    Some(text.utf16_cu_to_char(text.char_to_utf16_cu(line_start) + column))
}

/// The char range of `range`, clamped to keep `start <= end`. `None` when either endpoint
/// names a line the document does not have.
pub fn range_to_chars(text: RopeSlice, range: Range) -> Option<std::ops::Range<usize>> {
    let start = position_to_char(text, range.start)?;
    let end = position_to_char(text, range.end)?;
    Some(start..end.max(start))
}

#[cfg(test)]
mod tests {
    use ropey::Rope;

    use super::*;

    fn pos(line: usize, character: usize) -> Position {
        Position { line, character }
    }

    #[test]
    fn ascii_columns_are_char_columns() {
        let rope = Rope::from_str("hello\nworld\n");
        assert_eq!(position_to_char(rope.slice(..), pos(1, 1)), Some(7));
    }

    #[test]
    fn an_astral_char_counts_as_two_utf16_units() {
        // The emoji is one char but two UTF-16 code units, so 'b' is char 2, column 3.
        let rope = Rope::from_str("a😀b\n");
        assert_eq!(position_to_char(rope.slice(..), pos(0, 3)), Some(2));
    }

    #[test]
    fn a_bmp_non_ascii_char_counts_as_one_unit() {
        // é is two UTF-8 bytes but one UTF-16 unit: a byte-based conversion would be wrong.
        let rope = Rope::from_str("é = 1\n");
        assert_eq!(position_to_char(rope.slice(..), pos(0, 1)), Some(1));
    }

    #[test]
    fn a_column_past_the_line_end_clamps_to_that_line() {
        let rope = Rope::from_str("ab\ncd\n");
        let line_1_end = position_to_char(rope.slice(..), pos(0, 99)).expect("line 0 exists");
        assert!(line_1_end <= 3, "clamped inside line 0, got {line_1_end}");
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
}
