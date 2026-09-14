//! Between LSP positions, counted in UTF-16 code units, and keydo char offsets.

use keydo_core::line_ending::LineEnding;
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

/// A file and a place in it.
#[derive(Debug, Deserialize)]
pub struct Location {
    pub uri: String,
    /// Absent on a `WorkspaceSymbol` the server wants resolved before it will say where it is.
    #[serde(default)]
    pub range: Option<Range>,
}

/// A 1-based column, exact only for ASCII; use [`column_in`] when the text is in hand.
pub fn approximate_column(position: Position) -> usize {
    position.character + 1
}

/// The same column, converted exactly against the text.
pub fn column_in(text: RopeSlice, position: Position) -> usize {
    match position_to_char(text, position) {
        Some(char_idx) => char_idx - text.line_to_char(position.line) + 1,
        None => approximate_column(position),
    }
}

/// The char offset of `pos`, clamped to the line end, or `None` if the line does not exist.
pub fn position_to_char(text: RopeSlice, pos: Position) -> Option<usize> {
    if pos.line >= text.len_lines() {
        return None;
    }
    let line_start = text.line_to_char(pos.line);
    let column = pos.character.min(line_len_utf16(text, pos.line));
    Some(text.utf16_cu_to_char(text.char_to_utf16_cu(line_start) + column))
}

/// Where `char_idx` is in UTF-16 coordinates; an offset past the end names the end.
pub fn char_to_position(text: RopeSlice, char_idx: usize) -> Position {
    let char_idx = char_idx.min(text.len_chars());
    let line = text.char_to_line(char_idx);
    let line_start = text.line_to_char(line);
    let character = text.char_to_utf16_cu(char_idx) - text.char_to_utf16_cu(line_start);
    Position { line, character }
}

/// Where you end up after reading `text` starting from `pos`.
///
/// Used to find the far end of a range whose near end is already known, which is how an
/// incremental change describes what it replaced: the start is a position in the document as
/// it stands, and the end is that start plus however far the removed text reaches.
///
/// LSP counts a line ending as `\n`, `\r\n` or a bare `\r`, which is not what ropey counts —
/// it also breaks on `\u{b}`, `\u{c}`, `\u{85}` and the Unicode line and paragraph
/// separators. A server told a line number ropey agrees with but LSP does not is a server
/// editing the wrong line, so the walk is done here rather than by asking the rope.
///
/// A `\r` at the very end of `text` is left as a bare line break, which is what it is on its
/// own. An edit that splits a `\r\n` is the one case that cannot be said in LSP's
/// coordinates at all; [`sync`](crate::wire::sync) widens such a change rather than sending one.
pub fn traverse(pos: Position, text: RopeSlice) -> Position {
    let Position { mut line, mut character } = pos;
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\n' || ch == '\r' {
            if ch == '\r' && chars.peek() == Some(&'\n') {
                chars.next();
            }
            line += 1;
            character = 0;
        } else {
            character += ch.len_utf16();
        }
    }
    Position { line, character }
}

/// A line's length in UTF-16 code units, not counting the break that ends it.
fn line_len_utf16(text: RopeSlice, line: usize) -> usize {
    let slice = text.line(line);
    let mut units = slice.len_utf16_cu();
    let mut chars = slice.chars_at(slice.len_chars());
    match chars.prev() {
        Some('\n') => {
            units -= 1;
            if chars.prev() == Some('\r') {
                units -= 1;
            }
        }
        Some(last) if LineEnding::from_char(last).is_some() => units -= last.len_utf16(),
        _ => {}
    }
    units
}

/// The char range of `range`, clamped to keep `start <= end`.
pub fn range_to_chars(text: RopeSlice, range: Range) -> Option<std::ops::Range<usize>> {
    let start = position_to_char(text, range.start)?;
    let end = position_to_char(text, range.end)?;
    Some(start..end.max(start))
}

/// One replacement, in the server's coordinates.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct TextEdit {
    pub(crate) range: Range,
    #[serde(rename = "newText")]
    pub(crate) new_text: String,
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
        // é is two UTF-8 bytes but one UTF-16 unit.
        let rope = Rope::from_str("é = 1\n");
        assert_eq!(position_to_char(rope.slice(..), pos(0, 1)), Some(1));
    }

    #[test]
    fn a_column_past_the_line_end_clamps_to_that_line() {
        let rope = Rope::from_str("ab\ncd\n");

        let clamped = position_to_char(rope.slice(..), pos(0, 99)).expect("line 0 exists");

        assert_eq!(clamped, 2, "the end of \"ab\", before its newline");
        assert_eq!(rope.char(clamped), '\n', "and the newline is still the next char");
    }

    #[test]
    fn a_range_ending_at_a_line_end_stops_before_the_newline() {
        let rope = Rope::from_str("ab\ncd\n");

        let range = range_to_chars(rope.slice(..), Range { start: pos(0, 0), end: pos(0, 7) })
            .expect("both endpoints exist");

        assert_eq!(rope.slice(range), "ab");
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
}
