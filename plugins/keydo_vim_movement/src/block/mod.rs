//! Blocks of text: the same columns, as drawn, of some lines.

use keydo_core::graphemes;
use keydo_core::graphemes::next_column;
use keydo_core::graphemes::visual_width;

use crate::state::Caret;
use crate::state::LINE_ENDS;
use crate::text::Text;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Block {
    pub(crate) first: usize,
    pub(crate) last: usize,
    pub(crate) left: usize,
    /// The column past its last, or `None` when it goes to the ends of its lines.
    pub(crate) right: Option<usize>,
    pub(crate) tab_width: usize,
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
    visual_width(text.slice().slice(text.line_start(text.line_of(pos))..pos), tab_width)
}

/// The columns the character at `pos` takes, being drawn at `column`. A line's end takes one.
pub(crate) fn width_at(text: Text, pos: usize, column: usize, tab_width: usize) -> usize {
    if text.is_line_end(pos) {
        return 1;
    }
    next_column(text.slice().slice(pos..text.next(pos)), column, tab_width) - column
}

/// The first position of `line` at `column` or after, or the line's end, and its own column.
pub(crate) fn at_column(
    text: Text,
    line: usize,
    column: usize,
    tab_width: usize,
) -> (usize, usize) {
    let start = text.line_start(line);
    let on_line = text.slice().slice(start..text.line_end(line));
    let found = graphemes::char_at_column(on_line, column, tab_width);
    (start + found.char_idx, found.column)
}

/// The character of `line` drawn at `column`, or the line's end when it is shorter.
pub(crate) fn char_at_column(text: Text, line: usize, column: usize, tab_width: usize) -> usize {
    let (pos, reached) = at_column(text, line, column, tab_width);
    if reached > column { text.prev(pos) } else { pos }
}

#[cfg(test)]
mod tests;
