//! Between LSP positions, counted in UTF-16 code units, and keydo char offsets.

use gen_lsp_types::Position;
use gen_lsp_types::Range;
use keydo_core::line_ending::LineEnding;
use ropey::RopeSlice;

/// A 1-based column, exact only for ASCII; use [`column_in`] when the text is in hand.
pub fn approximate_column(position: Position) -> usize {
    position.character as usize + 1
}

/// The same column, converted exactly against the text.
pub fn column_in(text: RopeSlice, position: Position) -> usize {
    match position_to_char(text, position) {
        Some(char_idx) => char_idx - text.line_to_char(position.line as usize) + 1,
        None => approximate_column(position),
    }
}

/// The char offset of `pos`, clamped to the line end, or `None` if the line does not exist.
pub fn position_to_char(text: RopeSlice, pos: Position) -> Option<usize> {
    let line = pos.line as usize;
    if line >= text.len_lines() {
        return None;
    }
    let line_start = text.line_to_char(line);
    let column = (pos.character as usize).min(line_len_utf16(text, line));
    Some(text.utf16_cu_to_char(text.char_to_utf16_cu(line_start) + column))
}

/// Where `char_idx` is in UTF-16 coordinates; an offset past the end names the end.
pub fn char_to_position(text: RopeSlice, char_idx: usize) -> Position {
    let char_idx = char_idx.min(text.len_chars());
    let line = text.char_to_line(char_idx);
    let line_start = text.line_to_char(line);
    let character = text.char_to_utf16_cu(char_idx) - text.char_to_utf16_cu(line_start);
    Position { line: units(line), character: units(character) }
}

/// A count as the protocol carries it, stopping at the largest it can say rather than wrapping.
fn units(count: usize) -> u32 {
    u32::try_from(count).unwrap_or(u32::MAX)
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
/// coordinates at all; [`sync::incremental`](crate::wire::sync::incremental) returns `None` for
/// such a change, and the caller sends the whole document.
pub fn traverse(pos: Position, text: RopeSlice) -> Position {
    let Position { mut line, mut character } = pos;
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\n' || ch == '\r' {
            if ch == '\r' && chars.peek() == Some(&'\n') {
                chars.next();
            }
            line = line.saturating_add(1);
            character = 0;
        } else {
            character = character.saturating_add(ch.len_utf16() as u32);
        }
    }
    Position { line, character }
}

/// A line's length in UTF-16 code units, not counting the break that ends it.
pub(crate) fn line_len_utf16(text: RopeSlice, line: usize) -> usize {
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

#[cfg(test)]
mod tests;
