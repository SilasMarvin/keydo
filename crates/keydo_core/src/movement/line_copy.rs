//! Copying a selection onto the lines above or below it.

use std::collections::BTreeMap;

use keydo_stdx::rope::RopeSliceExt;
use ropey::RopeSlice;
use smallvec::SmallVec;

use crate::graphemes::next_column;
use crate::graphemes::prev_grapheme_boundary;
use crate::graphemes::visual_width;
use crate::line_ending::line_end_char_index;
use crate::movement::Direction;
use crate::selection::Range;
use crate::selection::Selection;

/// What a range and its copies have in common, and which lines they can be on: those a multiple of
/// its height apart.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Track {
    anchor_column: usize,
    head_column: usize,
    /// The lines from the head to the anchor.
    anchor_offset: isize,
    is_empty: bool,
    /// The head's line, modulo the height.
    phase: usize,
}

impl Track {
    fn height(&self) -> usize {
        self.anchor_offset.unsigned_abs() + 1
    }
}

/// `selection` with `count` copies of each range on the lines past it in `direction`, in the same
/// columns, passing over lines too short to have them. The primary range's last copy is primary.
pub(crate) fn copy_selection_on_line(
    text: RopeSlice,
    selection: &Selection,
    direction: Direction,
    count: usize,
    tab_width: usize,
) -> Selection {
    // Ranges on one track share its copies, so repeating a large count makes each only once.
    let mut tracks: BTreeMap<Track, Vec<(usize, Range)>> = BTreeMap::new();
    for &range in selection.iter() {
        let (track, line) = track_of(text, range, tab_width);
        tracks.entry(track).or_default().push((line, range));
    }

    let mut lines = Lines { text, tab_width, widths: vec![0; text.len_lines()] };
    let mut ranges: SmallVec<[Range; 1]> = selection.ranges().into();
    let mut primary = selection.primary();
    for (track, mut originals) in tracks {
        originals.sort_unstable_by_key(|(line, _)| *line);
        if direction == Direction::Backward {
            originals.reverse();
        }
        let mut originals = originals.into_iter().peekable();
        let mut next_line = originals.peek().map(|(line, _)| *line);
        // How many more copies the ranges passed so far make, and the primary one of them.
        let (mut left, mut primary_left) = (0usize, 0usize);
        while let Some(line) = next_line {
            let original = originals.next_if(|(at, _)| *at == line).map(|(_, range)| range);
            let range = match original {
                Some(range) => Some(range),
                None if left == 0 => {
                    next_line = originals.peek().map(|(line, _)| *line);
                    continue;
                }
                None => lines.copy(&track, line),
            };
            if let Some(range) = range {
                left = left.saturating_sub(1);
                if primary_left > 0 {
                    primary_left -= 1;
                    primary = range;
                }
                if original.is_none() {
                    ranges.push(range);
                }
            }
            if original.is_some() {
                left = count;
            }
            if original == Some(selection.primary()) {
                primary_left = count;
            }
            next_line = match direction {
                Direction::Forward => Some(line + track.height()),
                Direction::Backward => line.checked_sub(track.height()),
            }
            .filter(|&line| {
                let anchor = line.checked_add_signed(track.anchor_offset);
                line.max(anchor.unwrap_or(usize::MAX)) < text.len_lines()
            });
        }
    }
    let primary = ranges.iter().position(|range| *range == primary).unwrap_or(0);
    Selection::new(ranges, primary)
}

/// The track `range` is on, and its head's line.
fn track_of(text: RopeSlice, range: Range, tab_width: usize) -> (Track, usize) {
    // The characters at either end, both of them in the range.
    let anchor = if range.head < range.anchor {
        prev_grapheme_boundary(text, range.anchor)
    } else {
        range.anchor
    };
    let line_and_column = |pos| {
        let line = text.char_to_line(pos);
        (line, visual_width(text.slice(text.line_to_char(line)..pos), tab_width))
    };
    let (anchor_line, anchor_column) = line_and_column(anchor);
    let (head_line, head_column) = line_and_column(range.cursor(text));
    let mut track = Track {
        anchor_column,
        head_column,
        anchor_offset: anchor_line as isize - head_line as isize,
        is_empty: range.is_empty(),
        phase: 0,
    };
    track.phase = head_line % track.height();
    (track, head_line)
}

struct Lines<'a> {
    text: RopeSlice<'a>,
    tab_width: usize,
    /// One more than each line's width, or 0 until it is measured.
    widths: Vec<usize>,
}

impl Lines<'_> {
    /// The range on `track` with its head on `line`, when the lines it needs have its columns.
    fn copy(&mut self, track: &Track, line: usize) -> Option<Range> {
        let head = self.char_at_column(line, track.head_column)?;
        if track.is_empty {
            return Some(Range::point(head));
        }
        let anchor_line = line.checked_add_signed(track.anchor_offset)?;
        let anchor = self.char_at_column(anchor_line, track.anchor_column)?;
        Some(Range::point(anchor).put_cursor(self.text, head, true))
    }

    /// The character starting at `column` of `line`, or the end of its text when that is there.
    fn char_at_column(&mut self, line: usize, column: usize) -> Option<usize> {
        let width = &mut self.widths[line];
        if *width > 0 && *width <= column {
            return None;
        }
        let mut pos = self.text.line_to_char(line);
        let slice = self.text.slice(pos..line_end_char_index(&self.text, line));
        if *width == 0 {
            *width = visual_width(slice, self.tab_width) + 1;
            if *width <= column {
                return None;
            }
        }
        let mut at = 0;
        for grapheme in slice.graphemes() {
            if at >= column {
                break;
            }
            at = next_column(grapheme, at, self.tab_width);
            pos += grapheme.len_chars();
        }
        (at == column).then_some(pos)
    }
}

#[cfg(test)]
mod tests;
