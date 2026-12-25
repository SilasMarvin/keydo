//! Blocks of text: the same columns, as drawn, of some lines.

use keydo_core::graphemes::grapheme_width;
use keydo_core::graphemes::tab_width_at;

use crate::state::Caret;
use crate::state::LINE_ENDS;
use crate::text::Text;

/// How large a block is, for `.` to use again elsewhere.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct BlockSize {
    pub(crate) lines: usize,
    /// `None` when it goes to the ends of its lines, as after `$`.
    columns: Option<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Block {
    pub(crate) first: usize,
    pub(crate) last: usize,
    pub(crate) left: usize,
    /// The column past its last, or `None` when it goes to the ends of its lines.
    pub(crate) right: Option<usize>,
    tab_width: usize,
}

impl Block {
    /// The block between a caret's ends.
    pub(crate) fn of(text: Text, caret: Caret, tab_width: usize) -> Self {
        let (anchor, cursor) = (caret.anchor, caret.cursor);
        let start = |pos| column_of(text, pos, tab_width);
        let end = |pos| start(pos) + width_at(text, pos, start(pos), tab_width);
        let to_ends = caret.column == Some(LINE_ENDS);
        Self {
            first: text.line_of(caret.from()),
            last: text.line_of(caret.to()),
            left: start(anchor).min(start(cursor)),
            right: (!to_ends).then(|| end(anchor).max(end(cursor))),
            tab_width,
        }
    }

    /// The block of a size whose first corner is at `from`.
    pub(crate) fn sized(text: Text, from: usize, size: BlockSize, tab_width: usize) -> Self {
        let (first, left) = (text.line_of(from), column_of(text, from, tab_width));
        Self {
            first,
            last: (first + size.lines - 1).min(text.last_line()),
            left,
            right: size.columns.map(|columns| left + columns),
            tab_width,
        }
    }

    pub(crate) fn size(&self) -> BlockSize {
        let columns = self.right.map(|right| right - self.left);
        BlockSize { lines: self.last - self.first + 1, columns }
    }

    /// What the block has of `line`, or `None` when the line ends before it.
    pub(crate) fn on_line(&self, text: Text, line: usize) -> Option<(usize, usize)> {
        let (start, column) = at_column(text, line, self.left, self.tab_width);
        if column < self.left {
            return None;
        }
        let end = match self.right {
            Some(right) => at_column(text, line, right, self.tab_width).0,
            None => text.line_end(line),
        };
        Some((start, end.max(start)))
    }
}

/// The column `pos` is drawn at.
pub(crate) fn column_of(text: Text, pos: usize, tab_width: usize) -> usize {
    let mut at = text.line_start(text.line_of(pos));
    let mut column = 0;
    while at < pos {
        column += width_at(text, at, column, tab_width);
        at = text.next(at);
    }
    column
}

/// The columns the character at `pos` takes, being drawn at `column`. A line's end takes one.
pub(crate) fn width_at(text: Text, pos: usize, column: usize, tab_width: usize) -> usize {
    match text.char(pos) {
        None => 1,
        Some('\t') => tab_width_at(column, tab_width),
        Some(_) => grapheme_width(&text.string(pos, text.next(pos))),
    }
}

/// The first position of `line` at `column` or after, or the line's end, and its own column.
pub(crate) fn at_column(
    text: Text,
    line: usize,
    column: usize,
    tab_width: usize,
) -> (usize, usize) {
    let (mut pos, end) = (text.line_start(line), text.line_end(line));
    let mut at = 0;
    while at < column && pos < end {
        at += width_at(text, pos, at, tab_width);
        pos = text.next(pos);
    }
    (pos, at)
}

/// The character of `line` drawn at `column`, or the line's end when it is shorter.
pub(crate) fn char_at_column(text: Text, line: usize, column: usize, tab_width: usize) -> usize {
    let (pos, reached) = at_column(text, line, column, tab_width);
    if reached > column { text.prev(pos) } else { pos }
}

#[cfg(test)]
mod tests {
    use ropey::Rope;

    use super::*;

    fn block_of(text: &str, anchor: usize, cursor: usize) -> Vec<Option<String>> {
        let rope = Rope::from_str(text);
        let text = Text::new(rope.slice(..));
        let block = Block::of(text, Caret { anchor, cursor, column: None }, 4);
        let on_line = |line| block.on_line(text, line).map(|(start, end)| text.string(start, end));
        (block.first..=block.last).map(on_line).collect()
    }

    #[test]
    fn corners_can_be_either_way_around() {
        let expected = ["b", "e"].map(|it| Some(it.to_owned()));
        assert_eq!(block_of("abc\ndef\n", 1, 5), expected);
        assert_eq!(block_of("abc\ndef\n", 5, 1), expected);
    }

    #[test]
    fn columns_are_as_drawn() {
        // The tab is drawn over columns 0 to 3.
        let expected = [Some("x".to_owned()), Some("e".to_owned())];
        assert_eq!(block_of("\txy\nabcdef\n", 1, 8), expected);
        // The wide character takes two.
        let expected = [Some("b".to_owned()), Some("c".to_owned())];
        assert_eq!(block_of("\u{6f22}b\nabcd\n", 1, 5), expected);
    }

    #[test]
    fn a_line_that_ends_before_the_block_has_none_of_it() {
        let expected = [Some("cd".to_owned()), None, Some("gh".to_owned())];
        assert_eq!(block_of("abcd\na\nefgh\n", 2, 10), expected);
    }
}
