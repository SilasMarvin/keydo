//! Copying a selection onto the lines above or below it.

use std::borrow::Cow;

use keydo_stdx::rope::RopeSliceExt;
use ropey::RopeSlice;
use smallvec::SmallVec;

use crate::graphemes::grapheme_width;
use crate::graphemes::prev_grapheme_boundary;
use crate::graphemes::tab_width_at;
use crate::line_ending::line_end_char_index;
use crate::movement::Direction;
use crate::selection::Range;
use crate::selection::Selection;

/// `selection` with `count` copies of each range on the lines past it in `direction`, in the same
/// columns, passing over lines too short to have them. The primary range's last copy is primary.
pub(crate) fn copy_selection_on_line(
    text: RopeSlice,
    selection: &Selection,
    direction: Direction,
    count: usize,
    tab_width: usize,
) -> Selection {
    let mut ranges: SmallVec<[Range; 1]> = selection.ranges().into();
    let mut primary = selection.primary_index();
    for (index, range) in selection.iter().enumerate() {
        // The characters at either end, both of them in the range.
        let anchor = if range.head < range.anchor {
            prev_grapheme_boundary(text, range.anchor)
        } else {
            range.anchor
        };
        let (anchor_line, anchor_column) = line_and_column(text, anchor, tab_width);
        let (head_line, head_column) = line_and_column(text, range.cursor(text), tab_width);
        let height = anchor_line.abs_diff(head_line) + 1;

        let copies = (1..)
            .map_while(|n| {
                let line = |line: usize| match direction {
                    Direction::Forward => {
                        Some(line + n * height).filter(|line| *line < text.len_lines())
                    }
                    Direction::Backward => line.checked_sub(n * height),
                };
                line(anchor_line).zip(line(head_line))
            })
            .filter_map(|(anchor_line, head_line)| {
                let anchor = char_at_column(text, anchor_line, anchor_column, tab_width)?;
                let head = char_at_column(text, head_line, head_column, tab_width)?;
                Some(if range.is_empty() {
                    Range::point(head)
                } else {
                    Range::point(anchor).put_cursor(text, head, true)
                })
            });
        let before = ranges.len();
        ranges.extend(copies.take(count));
        if index == selection.primary_index() && ranges.len() > before {
            primary = ranges.len() - 1;
        }
    }
    Selection::new(ranges, primary)
}

fn line_and_column(text: RopeSlice, pos: usize, tab_width: usize) -> (usize, usize) {
    let line = text.char_to_line(pos);
    let before = text.slice(text.line_to_char(line)..pos);
    (line, before.graphemes().fold(0, |column, grapheme| next_column(grapheme, column, tab_width)))
}

/// The character starting at `column` of `line`, or the end of its text when that is there.
fn char_at_column(text: RopeSlice, line: usize, column: usize, tab_width: usize) -> Option<usize> {
    let mut pos = text.line_to_char(line);
    let mut at = 0;
    for grapheme in text.slice(pos..line_end_char_index(&text, line)).graphemes() {
        if at >= column {
            break;
        }
        at = next_column(grapheme, at, tab_width);
        pos += grapheme.len_chars();
    }
    (at == column).then_some(pos)
}

fn next_column(grapheme: RopeSlice, column: usize, tab_width: usize) -> usize {
    column
        + if grapheme == "\t" {
            tab_width_at(column, tab_width)
        } else {
            grapheme_width(&Cow::from(grapheme))
        }
}

#[cfg(test)]
mod tests;
