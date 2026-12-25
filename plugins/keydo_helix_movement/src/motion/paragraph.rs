//! Motions by paragraph, ported from helix-core. Blank lines separate paragraphs.

use keydo_core::graphemes::prev_grapheme_boundary;
use keydo_core::line_ending;
use keydo_core::movement::Movement;
use keydo_core::selection::Range;
use ropey::RopeSlice;

/// Move to the start of the previous paragraph.
pub fn move_prev_paragraph(
    slice: RopeSlice,
    range: Range,
    count: usize,
    behaviour: Movement,
) -> Range {
    let mut line = range.cursor_line(slice);
    let first_char = slice.line_to_char(line) == range.cursor(slice);
    let prev_line_empty = line_ending::rope_is_line_ending(slice.line(line.saturating_sub(1)));
    let curr_line_empty = line_ending::rope_is_line_ending(slice.line(line));
    let prev_empty_to_line = prev_line_empty && !curr_line_empty;

    // Skip the character before the paragraph boundary.
    if prev_empty_to_line && !first_char {
        line += 1;
    }
    let mut lines = slice.lines_at(line);
    lines.reverse();
    let mut lines = lines.map(line_ending::rope_is_line_ending).peekable();
    let mut last_line = line;
    for _ in 0..count {
        while lines.next_if(|&e| e).is_some() {
            line -= 1;
        }
        while lines.next_if(|&e| !e).is_some() {
            line -= 1;
        }
        if line == last_line {
            break;
        }
        last_line = line;
    }

    let head = slice.line_to_char(line);
    let anchor = if behaviour == Movement::Move {
        // Exclude the first character after the paragraph boundary.
        if prev_empty_to_line && first_char { range.cursor(slice) } else { range.head }
    } else {
        range.put_cursor(slice, head, true).anchor
    };
    Range::new(anchor, head)
}

/// Move to the start of the next paragraph.
pub fn move_next_paragraph(
    slice: RopeSlice,
    range: Range,
    count: usize,
    behaviour: Movement,
) -> Range {
    let mut line = range.cursor_line(slice);
    let last_char =
        prev_grapheme_boundary(slice, slice.line_to_char(line + 1)) == range.cursor(slice);
    let curr_line_empty = line_ending::rope_is_line_ending(slice.line(line));
    let next_line_empty = line_ending::rope_is_line_ending(
        slice.line(slice.len_lines().saturating_sub(1).min(line + 1)),
    );
    let curr_empty_to_line = curr_line_empty && !next_line_empty;

    // Skip the character after the paragraph boundary.
    if curr_empty_to_line && last_char {
        line += 1;
    }
    let mut lines = slice.lines_at(line).map(line_ending::rope_is_line_ending).peekable();
    let mut last_line = line;
    for _ in 0..count {
        while lines.next_if(|&e| !e).is_some() {
            line += 1;
        }
        while lines.next_if(|&e| e).is_some() {
            line += 1;
        }
        if line == last_line {
            break;
        }
        last_line = line;
    }

    let head = slice.line_to_char(line);
    let anchor = if behaviour == Movement::Move {
        if curr_empty_to_line && last_char { range.head } else { range.cursor(slice) }
    } else {
        range.put_cursor(slice, head, true).anchor
    };
    Range::new(anchor, head)
}

#[cfg(test)]
mod tests {
    use ropey::Rope;

    use super::*;

    #[test]
    fn next_paragraph_selects_to_next_paragraph_start() {
        let rope = Rope::from("one\n\ntwo\n");
        let slice = rope.slice(..);

        let range = move_next_paragraph(slice, Range::point(0), 1, Movement::Move);
        // Selects "one\n\n" with the head at the start of "two".
        assert_eq!((range.anchor, range.head), (0, 5));

        // Clamps at the end of the document.
        let range = move_next_paragraph(slice, range, 5, Movement::Move);
        assert_eq!(range.head, slice.len_chars());
    }

    #[test]
    fn prev_paragraph_moves_to_paragraph_start() {
        let rope = Rope::from("one\n\ntwo words\n");
        let slice = rope.slice(..);

        // Cursor on 'w' of "words".
        let range = move_prev_paragraph(slice, Range::point(9), 1, Movement::Move);
        assert_eq!(range.head, 5);

        // A second application crosses the blank line to the file start.
        let range = move_prev_paragraph(slice, range, 1, Movement::Move);
        assert_eq!(range.head, 0);
    }
}
