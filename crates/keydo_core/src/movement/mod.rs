//! What movement plugins share: finding brackets and pairs, moving by row, and reshaping and
//! editing what is selected.
//!
//! Something belongs in core when more than one kind of movement could use it as it is, or when it
//! needs what only core has, such as the layout of the text. Where a motion by character,
//! word or line leaves the selection differs between movements, so each plugin has its own. An
//! `Editor` applies them with [`transform_selection`] and [`transform_selection_by_row`].
//!
//! These functions are free of any widget state, so they can be tested against plain ropes.
//!
//! # Naming
//!
//! Core and the bundled movements name motions alike:
//!
//! - `move_*` is a relative displacement: the destination is measured from the current cursor
//!   (chars, lines, words, paragraphs, pages). Repeating one keeps moving, and a count multiplies
//!   it.
//! - `goto_*` is an absolute landmark: the destination is a fixed place (line start/end, file
//!   start, last line, matching bracket) no matter where the cursor is. A count never repeats a
//!   goto; where one applies (`goto_line`, `goto_column`) it selects the landmark instead.
//! - `extend_*`/`shrink_*`/`collapse_*` reshape the selection rather than move the cursor.
//! - `select_*` replaces the selection with something at the cursor, such as a word.
//!
//! `align_*` and `scroll_*` move the viewport instead of the cursor.
//!
//! [`transform_selection`]: crate::tui::widget::editor::Editor::transform_selection
//! [`transform_selection_by_row`]: crate::tui::widget::editor::Editor::transform_selection_by_row

use ropey::RopeSlice;

use crate::selection::Range;

pub mod bracket;
pub mod case;
pub mod increment;
pub(crate) mod indent;
pub(crate) mod line_copy;
pub mod pair;
pub mod vertical;

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum Direction {
    Forward,
    Backward,
}

impl Direction {
    /// The other direction.
    #[must_use]
    pub fn reversed(self) -> Self {
        match self {
            Self::Forward => Self::Backward,
            Self::Backward => Self::Forward,
        }
    }
}

#[derive(Copy, Clone, PartialEq, Eq)]
pub enum Movement {
    Extend,
    Move,
}

/// Move the cursor to the start of 1-based `line`, clamped to the last
/// (non-blank) line of the document.
pub fn goto_line(slice: RopeSlice, range: Range, line: usize, behaviour: Movement) -> Range {
    let line = line.saturating_sub(1).min(last_nonblank_line(slice));
    let pos = slice.line_to_char(line);
    range.put_cursor(slice, pos, behaviour == Movement::Extend)
}

/// Index of the last line of the document, skipping a blank final line — the
/// phantom line a trailing newline leaves behind. Only the final line is
/// inspected: `"a\n\n"` reports line 1, which is itself blank.
pub fn last_nonblank_line(slice: RopeSlice) -> usize {
    if slice.line(slice.len_lines() - 1).len_chars() == 0 {
        slice.len_lines().saturating_sub(2)
    } else {
        slice.len_lines() - 1
    }
}

/// Select the full line(s) the range covers, line ending included, and `count - 1` lines below. If
/// the range already covers exactly those lines, extend it by `count` lines.
pub fn extend_line_below(slice: RopeSlice, range: Range, count: usize) -> Range {
    let line_start = |line: usize| slice.line_to_char(line.min(slice.len_lines()));
    let (start_line, end_line) = range.line_range(slice);
    let start = line_start(start_line);
    let covers_lines = range.from() == start && range.to() == line_start(end_line + 1);
    let last_line = if covers_lines { end_line + count } else { end_line + count.max(1) - 1 };

    Range::new(start, line_start(last_line + 1))
}

/// Collapse the range to a point at its block cursor.
pub fn collapse_selection(slice: RopeSlice, range: Range) -> Range {
    Range::point(range.cursor(slice))
}

/// Extend the range to cover the full lines it touches, line endings
/// included, preserving its direction.
pub fn extend_to_line_bounds(slice: RopeSlice, range: Range) -> Range {
    let (start_line, end_line) = range.line_range(slice);
    let start = slice.line_to_char(start_line);
    let end = slice.line_to_char((end_line + 1).min(slice.len_lines()));
    Range::new(start, end).with_direction(range.direction())
}

/// Shrink the range to line boundaries inside it: partially-covered lines at
/// either end are dropped. Single-line ranges are left untouched.
pub fn shrink_to_line_bounds(slice: RopeSlice, range: Range) -> Range {
    let (start_line, end_line) = range.line_range(slice);
    if start_line == end_line {
        return range;
    }

    let mut start = slice.line_to_char(start_line);
    // A partially-covered first line is dropped from the selection.
    if start != range.from() {
        start = slice.line_to_char((start_line + 1).min(slice.len_lines()));
    }
    // The end sits one past the covered lines' line ending; if the last line
    // is only partially covered, drop it.
    let mut end = slice.line_to_char((end_line + 1).min(slice.len_lines()));
    if end != range.to() {
        end = slice.line_to_char(end_line);
    }

    Range::new(start, end).with_direction(range.direction())
}

/// Index of the first char at or after `pos` that fails `fun`, or `None` if
/// every char through the end of the document matches.
pub fn skip_while<F>(slice: RopeSlice, pos: usize, fun: F) -> Option<usize>
where
    F: Fn(char) -> bool,
{
    let mut chars = slice.chars_at(pos).enumerate();
    chars.find_map(|(i, c)| if !fun(c) { Some(pos + i) } else { None })
}

/// Index one past the last char before `pos` that fails `fun`, scanning
/// backwards, or `None` if every char back to the document start matches.
pub fn backwards_skip_while<F>(slice: RopeSlice, pos: usize, fun: F) -> Option<usize>
where
    F: Fn(char) -> bool,
{
    let mut chars_starting_from_next = slice.chars_at(pos);
    let mut backwards = std::iter::from_fn(|| chars_starting_from_next.prev()).enumerate();
    backwards.find_map(|(i, c)| if !fun(c) { Some(pos.saturating_sub(i)) } else { None })
}

#[cfg(test)]
mod tests;
