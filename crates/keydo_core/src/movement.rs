//! Pure movement functions operating on `(RopeSlice, Range)`.
//!
//! These are the building blocks for editor movement commands. They are kept
//! free of any widget or buffer state so they can be unit tested against
//! plain rope fixtures. The word-motion logic is ported from helix-core.
//!
//! # Naming
//!
//! - `move_*` is a relative displacement: the destination is measured from the current cursor
//!   (chars, lines, words, paragraphs, pages). Repeating one keeps moving, and a count multiplies
//!   it.
//! - `goto_*` is an absolute landmark: the destination is a fixed place (line start/end, file
//!   start, last line, matching bracket) no matter where the cursor is. A count never repeats a
//!   goto; where one applies (`goto_line`, `goto_column`) it selects the landmark instead.
//! - `extend_*`/`shrink_*`/`collapse_*` reshape the selection rather than move the cursor.
//!
//! The same prefixes carry through the `Editor` wrappers and the movement
//! plugins' action names, with `align_*`/`scroll_*` added there for
//! operations that move the viewport instead of the cursor.

use keydo_stdx::rope::RopeSliceExt;
use ropey::RopeSlice;
use ropey::iter::Chars;

use crate::chars::CharCategory;
use crate::chars::categorize_char;
use crate::chars::char_is_line_ending;
use crate::graphemes::next_grapheme_boundary;
use crate::graphemes::nth_next_grapheme_boundary;
use crate::graphemes::nth_prev_grapheme_boundary;
use crate::graphemes::prev_grapheme_boundary;
use crate::line_ending;
use crate::position::Position;
use crate::position::char_idx_at_visual_block_offset;
use crate::position::char_idx_at_visual_offset;
use crate::position::visual_offset_from_block;
use crate::selection::Range;
use crate::tui::widget::document::formatter::TextFormat;
use crate::tui::widget::document::text_annotation::TextAnnotations;

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum Direction {
    Forward,
    Backward,
}

#[derive(Copy, Clone, PartialEq, Eq)]
pub enum Movement {
    Extend,
    Move,
}

pub fn move_horizontally(
    slice: RopeSlice,
    range: Range,
    dir: Direction,
    count: usize,
    behaviour: Movement,
) -> Range {
    let pos = range.cursor(slice);

    let new_pos = match dir {
        Direction::Forward => nth_next_grapheme_boundary(slice, pos, count),
        Direction::Backward => nth_prev_grapheme_boundary(slice, pos, count),
    };

    range.put_cursor(slice, new_pos, behaviour == Movement::Extend)
}

/// Move the cursor `count` text lines up or down.
///
/// Writes the requested visual column to [`Range::old_visual_position`] after
/// every jump so the next jump restores the visual column on wider target
/// lines. The cursor clamps to the line's last grapheme on shorter targets
/// but the requested column survives. Does not cross soft-wrap boundaries —
/// see [`move_vertically_visual`] for the visual-line counterpart.
pub fn move_vertically(
    slice: RopeSlice,
    range: Range,
    dir: Direction,
    count: usize,
    behaviour: Movement,
    text_fmt: &TextFormat,
    annotations: &mut TextAnnotations,
) -> Range {
    if count == 0 {
        return range;
    }
    // Drop virtual lines so the formatter doesn't strand the cursor on a
    // row that doesn't exist in the buffer.
    annotations.clear_line_annotations();

    let pos = range.cursor(slice);
    let line_idx = slice.char_to_line(pos);
    let line_start = slice.line_to_char(line_idx);
    let visual_pos = visual_offset_from_block(slice, line_start, pos, text_fmt, annotations).0;

    let mut new = range.old_visual_position.unwrap_or(visual_pos);
    new.row = new.row.max(visual_pos.row);

    let mut new_line_idx = match dir {
        Direction::Forward => line_idx.saturating_add(count),
        Direction::Backward => line_idx.saturating_sub(count),
    };

    // Trim the target line's terminator so the visual-row search doesn't
    // spill onto the next block on the last line.
    let line = if new_line_idx >= slice.len_lines() - 1 {
        new_line_idx = slice.len_lines() - 1;
        slice
    } else {
        let new_line_end = prev_grapheme_boundary(slice, slice.line_to_char(new_line_idx + 1));
        slice.slice(..new_line_end)
    };

    let new_line_start = line.line_to_char(new_line_idx);
    let (new_pos, _) = char_idx_at_visual_block_offset(
        line,
        new_line_start,
        new.row,
        new.col,
        text_fmt,
        annotations,
    );

    // Extending the selection past the end of a blank line is a no-op so
    // the anchor doesn't get dragged through line endings.
    if behaviour == Movement::Extend && slice.line(new_line_idx).len_chars() == 0 {
        return range;
    }

    let mut result = range.put_cursor(slice, new_pos, behaviour == Movement::Extend);
    result.old_visual_position = Some(new);
    result
}

/// Move the cursor `count` visual lines up or down, crossing soft-wrap
/// boundaries. Falls back to [`move_vertically`] when soft-wrap is disabled.
pub fn move_vertically_visual(
    slice: RopeSlice,
    range: Range,
    dir: Direction,
    count: usize,
    behaviour: Movement,
    text_fmt: &TextFormat,
    annotations: &mut TextAnnotations,
) -> Range {
    if !text_fmt.soft_wrap {
        return move_vertically(slice, range, dir, count, behaviour, text_fmt, annotations);
    }
    annotations.clear_line_annotations();

    let pos = range.cursor(slice);
    // Anchor `visual_offset_from_block` at the cursor itself and cap the scan
    // there: the function returns the cursor's visual (row, col) within its
    // current block plus that block's start char offset (`block_off`).
    let (visual_pos, block_off) = visual_offset_from_block(slice, pos, pos, text_fmt, annotations);
    let new_col = range.old_visual_position.map_or(visual_pos.col, |p| p.col);

    // We feed `char_idx_at_visual_offset` an *absolute* target row in the
    // block: `visual_pos.row + count` (or minus, going up). Because we
    // pass `block_off` as the anchor (which is visual row 0 of the block),
    // the function's internal conversion (`row_offset += visual_pos_in_block.row`)
    // is a no-op — `visual_pos_in_block.row` is always 0 here — and the
    // value lands in `char_idx_at_visual_block_offset` verbatim.
    let row_off = match dir {
        Direction::Forward => count as isize + visual_pos.row as isize,
        Direction::Backward => -(count as isize) + visual_pos.row as isize,
    };
    let (mut new_pos, virtual_rows) =
        char_idx_at_visual_offset(slice, block_off, row_off, new_col, text_fmt, annotations);
    // Step over virtual rows so a forward jump lands on the next real text
    // line instead of the empty row above it. Backward has nothing to step
    // over: the helper already walks into the previous block if needed.
    if dir == Direction::Forward {
        new_pos += (virtual_rows != 0) as usize;
    }

    if behaviour == Movement::Extend && slice.line(slice.char_to_line(new_pos)).len_chars() == 0 {
        return range;
    }

    // Visual mode uses row-offset semantics on the next call, so the row slot
    // of `old_visual_position` is unused; reset it to 0 to keep the cached
    // state self-explanatory.
    let mut result = range.put_cursor(slice, new_pos, behaviour == Movement::Extend);
    result.old_visual_position = Some(Position::new(0, new_col));
    result
}

pub fn move_next_word_start(slice: RopeSlice, range: Range, count: usize) -> Range {
    word_move(slice, range, count, WordMotionTarget::NextWordStart)
}

pub fn move_next_word_end(slice: RopeSlice, range: Range, count: usize) -> Range {
    word_move(slice, range, count, WordMotionTarget::NextWordEnd)
}

pub fn move_prev_word_start(slice: RopeSlice, range: Range, count: usize) -> Range {
    word_move(slice, range, count, WordMotionTarget::PrevWordStart)
}

pub fn move_prev_word_end(slice: RopeSlice, range: Range, count: usize) -> Range {
    word_move(slice, range, count, WordMotionTarget::PrevWordEnd)
}

pub fn move_next_long_word_start(slice: RopeSlice, range: Range, count: usize) -> Range {
    word_move(slice, range, count, WordMotionTarget::NextLongWordStart)
}

pub fn move_next_long_word_end(slice: RopeSlice, range: Range, count: usize) -> Range {
    word_move(slice, range, count, WordMotionTarget::NextLongWordEnd)
}

pub fn move_prev_long_word_start(slice: RopeSlice, range: Range, count: usize) -> Range {
    word_move(slice, range, count, WordMotionTarget::PrevLongWordStart)
}

pub fn move_prev_long_word_end(slice: RopeSlice, range: Range, count: usize) -> Range {
    word_move(slice, range, count, WordMotionTarget::PrevLongWordEnd)
}

/// Whether the line is blank (contains only line-ending characters).
fn rope_is_line_ending(line: RopeSlice) -> bool {
    line.chars().all(char_is_line_ending)
}

/// Move to the start of the previous paragraph (ported from helix-core).
/// Paragraphs are separated by blank lines.
pub fn move_prev_paragraph(
    slice: RopeSlice,
    range: Range,
    count: usize,
    behaviour: Movement,
) -> Range {
    let mut line = range.cursor_line(slice);
    let first_char = slice.line_to_char(line) == range.cursor(slice);
    let prev_line_empty = rope_is_line_ending(slice.line(line.saturating_sub(1)));
    let curr_line_empty = rope_is_line_ending(slice.line(line));
    let prev_empty_to_line = prev_line_empty && !curr_line_empty;

    // Skip the character before the paragraph boundary.
    if prev_empty_to_line && !first_char {
        line += 1;
    }
    let mut lines = slice.lines_at(line);
    lines.reverse();
    let mut lines = lines.map(rope_is_line_ending).peekable();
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

/// Move to the start of the next paragraph (ported from helix-core).
/// Paragraphs are separated by blank lines.
pub fn move_next_paragraph(
    slice: RopeSlice,
    range: Range,
    count: usize,
    behaviour: Movement,
) -> Range {
    let mut line = range.cursor_line(slice);
    let last_char =
        prev_grapheme_boundary(slice, slice.line_to_char(line + 1)) == range.cursor(slice);
    let curr_line_empty = rope_is_line_ending(slice.line(line));
    let next_line_empty =
        rope_is_line_ending(slice.line(slice.len_lines().saturating_sub(1).min(line + 1)));
    let curr_empty_to_line = curr_line_empty && !next_line_empty;

    // Skip the character after the paragraph boundary.
    if curr_empty_to_line && last_char {
        line += 1;
    }
    let mut lines = slice.lines_at(line).map(rope_is_line_ending).peekable();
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

/// Move the cursor to the first column of the line it is on.
pub fn goto_line_start(slice: RopeSlice, range: Range, behaviour: Movement) -> Range {
    let line = range.cursor_line(slice);
    let pos = slice.line_to_char(line);
    range.put_cursor(slice, pos, behaviour == Movement::Extend)
}

/// Move the cursor to the last grapheme of the line it is on (before the
/// line ending).
pub fn goto_line_end(slice: RopeSlice, range: Range, behaviour: Movement) -> Range {
    let line = range.cursor_line(slice);
    let line_start = slice.line_to_char(line);
    let pos = prev_grapheme_boundary(slice, line_ending::line_end_char_index(&slice, line))
        .max(line_start);
    range.put_cursor(slice, pos, behaviour == Movement::Extend)
}

/// Move the cursor one past the last grapheme of the line (onto the line
/// ending). Insert-mode `End` semantics.
pub fn goto_line_end_newline(slice: RopeSlice, range: Range, behaviour: Movement) -> Range {
    let line = range.cursor_line(slice);
    let pos = line_ending::line_end_char_index(&slice, line);
    range.put_cursor(slice, pos, behaviour == Movement::Extend)
}

/// Move the cursor to the first non-whitespace grapheme of the line it is on.
pub fn goto_first_nonwhitespace(slice: RopeSlice, range: Range, behaviour: Movement) -> Range {
    let line = range.cursor_line(slice);
    let line_start = slice.line_to_char(line);
    let pos = match slice.line(line).first_non_whitespace_char() {
        Some(offset) => line_start + offset,
        None => line_start,
    };
    range.put_cursor(slice, pos, behaviour == Movement::Extend)
}

/// Move the cursor to the start of the document.
pub fn goto_file_start(slice: RopeSlice, range: Range, behaviour: Movement) -> Range {
    range.put_cursor(slice, 0, behaviour == Movement::Extend)
}

/// Move the cursor to the start of the last (non-blank) line of the document.
pub fn goto_last_line(slice: RopeSlice, range: Range, behaviour: Movement) -> Range {
    let pos = slice.line_to_char(last_nonblank_line(slice));
    range.put_cursor(slice, pos, behaviour == Movement::Extend)
}

/// Move the cursor to the start of 1-based `line`, clamped to the last
/// (non-blank) line of the document.
pub fn goto_line(slice: RopeSlice, range: Range, line: usize, behaviour: Movement) -> Range {
    let line = line.saturating_sub(1).min(last_nonblank_line(slice));
    let pos = slice.line_to_char(line);
    range.put_cursor(slice, pos, behaviour == Movement::Extend)
}

/// Move the cursor to 1-based `column` on its line, clamped to the line
/// ending.
pub fn goto_column(slice: RopeSlice, range: Range, column: usize, behaviour: Movement) -> Range {
    let line = range.cursor_line(slice);
    let line_start = slice.line_to_char(line);
    let line_end = line_ending::line_end_char_index(&slice, line);
    let pos = nth_next_grapheme_boundary(slice, line_start, column.saturating_sub(1)).min(line_end);
    range.put_cursor(slice, pos, behaviour == Movement::Extend)
}

/// Index of the last line of the document, skipping a blank final line.
fn last_nonblank_line(slice: RopeSlice) -> usize {
    if slice.line(slice.len_lines() - 1).len_chars() == 0 {
        slice.len_lines().saturating_sub(2)
    } else {
        slice.len_lines() - 1
    }
}

/// Bracket pairs recognized by [`goto_matching_bracket`].
const BRACKETS: [(char, char); 9] = [
    ('(', ')'),
    ('{', '}'),
    ('[', ']'),
    ('<', '>'),
    ('\u{2018}', '\u{2019}'), // ‘ ’
    ('\u{201C}', '\u{201D}'), // “ ”
    ('\u{00AB}', '\u{00BB}'), // « »
    ('\u{300C}', '\u{300D}'), // 「 」
    ('\u{FF08}', '\u{FF09}'), // （ ）
];

/// Cap on how far the bracket scan looks, so a pathological document can't
/// stall input handling (same limit as helix).
const BRACKET_MATCH_LIMIT: usize = 16384;

/// Plaintext scan for the bracket matching the one at `pos`, counting
/// nesting depth. Returns `None` if `pos` is not on a bracket or no match
/// is found within [`BRACKET_MATCH_LIMIT`] characters.
fn find_matching_bracket(slice: RopeSlice, pos: usize) -> Option<usize> {
    let bracket = slice.get_char(pos)?;
    let (open, close) =
        BRACKETS.iter().find(|(open, close)| *open == bracket || *close == bracket)?;
    let forward = bracket == *open;
    let other = if forward { *close } else { *open };

    let mut chars = slice.chars_at(if forward { pos + 1 } else { pos });
    let mut depth = 1usize;
    for i in 0..BRACKET_MATCH_LIMIT {
        let candidate = if forward { chars.next() } else { chars.prev() }?;
        if candidate == bracket {
            depth += 1;
        } else if candidate == other {
            depth -= 1;
            if depth == 0 {
                return Some(if forward { pos + i + 1 } else { pos - i - 1 });
            }
        }
    }
    None
}

/// Move the cursor to the bracket matching the one under it. No-op when the
/// cursor is not on a bracket or the match is not found.
pub fn goto_matching_bracket(slice: RopeSlice, range: Range, behaviour: Movement) -> Range {
    match find_matching_bracket(slice, range.cursor(slice)) {
        Some(pos) => range.put_cursor(slice, pos, behaviour == Movement::Extend),
        None => range,
    }
}

/// Char index of the `n`th occurrence of `ch` searching from `start`: at or
/// after `start` when forward, strictly before `start` when backward. `n`
/// counts from 1. Returns `None` if fewer than `n` occurrences exist or
/// `start` is past the end. Not line-restricted — newlines match like any
/// other char, matching helix's `find_nth_char`.
fn find_nth_char(
    slice: RopeSlice,
    ch: char,
    start: usize,
    n: usize,
    direction: Direction,
) -> Option<usize> {
    if n == 0 || start > slice.len_chars() {
        return None;
    }
    let mut remaining = n;
    match direction {
        Direction::Forward => {
            for (offset, c) in slice.chars_at(start).enumerate() {
                if c == ch {
                    remaining -= 1;
                    if remaining == 0 {
                        return Some(start + offset);
                    }
                }
            }
            None
        }
        Direction::Backward => {
            let mut idx = start;
            let mut chars = slice.chars_at(start);
            while let Some(c) = chars.prev() {
                idx -= 1;
                if c == ch {
                    remaining -= 1;
                    if remaining == 0 {
                        return Some(idx);
                    }
                }
            }
            None
        }
    }
}

/// Move the cursor to the `n`th occurrence of `ch` from the cursor. `inclusive`
/// lands on the char (`f`/`F`); otherwise one short of it (`t`/`T`). Ported
/// from helix's `find_char`: selection-first, so a plain [`Movement::Move`]
/// collapses to a point at the old cursor and extends to the target. No-op when
/// the char is not found.
fn find_char(
    slice: RopeSlice,
    range: Range,
    ch: char,
    n: usize,
    inclusive: bool,
    direction: Direction,
    behaviour: Movement,
) -> Range {
    let anchor = range.cursor(slice);
    let head = next_grapheme_boundary(slice, anchor);
    // Offsets mirror helix exactly: forward searches start one grapheme past
    // the cursor (two for till, so a repeated `t` advances); backward searches
    // start at the cursor (one before for till).
    let start = match (inclusive, direction) {
        (true, Direction::Forward) => head,
        (true, Direction::Backward) => anchor,
        (false, Direction::Forward) => head + 1,
        (false, Direction::Backward) => anchor.saturating_sub(1),
    };
    let Some(found) = find_nth_char(slice, ch, start, n, direction) else {
        return range;
    };
    let pos = match (inclusive, direction) {
        (true, _) => found,
        (false, Direction::Forward) => found - 1,
        (false, Direction::Backward) => found + 1,
    };
    let base = match behaviour {
        Movement::Move => Range::point(anchor),
        Movement::Extend => range,
    };
    base.put_cursor(slice, pos, true)
}

/// Move to the `n`th next occurrence of `ch`, landing on it.
pub fn find_next_char(
    slice: RopeSlice,
    range: Range,
    ch: char,
    n: usize,
    behaviour: Movement,
) -> Range {
    find_char(slice, range, ch, n, true, Direction::Forward, behaviour)
}

/// Move to the `n`th previous occurrence of `ch`, landing on it.
pub fn find_prev_char(
    slice: RopeSlice,
    range: Range,
    ch: char,
    n: usize,
    behaviour: Movement,
) -> Range {
    find_char(slice, range, ch, n, true, Direction::Backward, behaviour)
}

/// Move to just before the `n`th next occurrence of `ch`.
pub fn find_till_char(
    slice: RopeSlice,
    range: Range,
    ch: char,
    n: usize,
    behaviour: Movement,
) -> Range {
    find_char(slice, range, ch, n, false, Direction::Forward, behaviour)
}

/// Move to just after the `n`th previous occurrence of `ch`.
pub fn till_prev_char(
    slice: RopeSlice,
    range: Range,
    ch: char,
    n: usize,
    behaviour: Movement,
) -> Range {
    find_char(slice, range, ch, n, false, Direction::Backward, behaviour)
}

/// Select the full line(s) the range covers, line ending included. If the
/// range already covers exactly those lines, extend it by one more line.
pub fn extend_line_below(slice: RopeSlice, range: Range) -> Range {
    let (start_line, end_line) = range.line_range(slice);
    let start = slice.line_to_char(start_line);
    let mut end = slice.line_to_char((end_line + 1).min(slice.len_lines()));

    if range.from() == start && range.to() == end {
        end = slice.line_to_char((end_line + 2).min(slice.len_lines()));
    }

    Range::new(start, end)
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

fn word_move(slice: RopeSlice, range: Range, count: usize, target: WordMotionTarget) -> Range {
    let is_prev = matches!(
        target,
        WordMotionTarget::PrevWordStart
            | WordMotionTarget::PrevLongWordStart
            | WordMotionTarget::PrevWordEnd
            | WordMotionTarget::PrevLongWordEnd
    );

    // Special-case early-out.
    if (is_prev && range.head == 0) || (!is_prev && range.head == slice.len_chars()) {
        return range;
    }

    // Prepare the range appropriately based on the target movement
    // direction.  This is addressing two things at once:
    //
    //   1. Block-cursor semantics.
    //   2. The anchor position being irrelevant to the output result.
    #[allow(clippy::collapsible_else_if)] // Makes the structure clearer in this case.
    let start_range = if is_prev {
        if range.anchor < range.head {
            Range::new(range.head, prev_grapheme_boundary(slice, range.head))
        } else {
            Range::new(next_grapheme_boundary(slice, range.head), range.head)
        }
    } else {
        if range.anchor < range.head {
            Range::new(prev_grapheme_boundary(slice, range.head), range.head)
        } else {
            Range::new(range.head, next_grapheme_boundary(slice, range.head))
        }
    };

    // Do the main work.
    let mut range = start_range;
    for _ in 0..count {
        let next_range = slice.chars_at(range.head).range_to_target(target, range);
        if range == next_range {
            break;
        }
        range = next_range;
    }
    range
}

/// Possible targets of a word motion
#[derive(Copy, Clone, Debug)]
pub enum WordMotionTarget {
    NextWordStart,
    NextWordEnd,
    PrevWordStart,
    PrevWordEnd,
    // A "Long word" (also known as a WORD in Vim/Kakoune) is strictly
    // delimited by whitespace, and can consist of punctuation as well
    // as alphanumerics.
    NextLongWordStart,
    NextLongWordEnd,
    PrevLongWordStart,
    PrevLongWordEnd,
}

pub trait CharHelpers {
    fn range_to_target(&mut self, target: WordMotionTarget, origin: Range) -> Range;
}

impl CharHelpers for Chars<'_> {
    /// Note: this only changes the anchor of the range if the head is effectively
    /// starting on a boundary (either directly or after skipping newline characters).
    /// Any other changes to the anchor should be handled by the calling code.
    fn range_to_target(&mut self, target: WordMotionTarget, origin: Range) -> Range {
        let is_prev = matches!(
            target,
            WordMotionTarget::PrevWordStart
                | WordMotionTarget::PrevLongWordStart
                | WordMotionTarget::PrevWordEnd
                | WordMotionTarget::PrevLongWordEnd
        );

        // Reverse the iterator if needed for the motion direction.
        if is_prev {
            self.reverse();
        }

        // Function to advance index in the appropriate motion direction.
        let advance: &dyn Fn(&mut usize) =
            if is_prev { &|idx| *idx = idx.saturating_sub(1) } else { &|idx| *idx += 1 };

        // Initialize state variables.
        let mut anchor = origin.anchor;
        let mut head = origin.head;
        let mut prev_ch = {
            let ch = self.prev();
            if ch.is_some() {
                self.next();
            }
            ch
        };

        // Skip any initial newline characters.
        while let Some(ch) = self.next() {
            if char_is_line_ending(ch) {
                prev_ch = Some(ch);
                advance(&mut head);
            } else {
                self.prev();
                break;
            }
        }
        if prev_ch.map(char_is_line_ending).unwrap_or(false) {
            anchor = head;
        }

        // Find our target position(s).
        let head_start = head;
        #[allow(clippy::while_let_on_iterator)] // Clippy's suggestion to fix doesn't work here.
        while let Some(next_ch) = self.next() {
            if prev_ch.is_none() || reached_target(target, prev_ch.unwrap(), next_ch) {
                if head == head_start {
                    anchor = head;
                } else {
                    break;
                }
            }
            prev_ch = Some(next_ch);
            advance(&mut head);
        }

        // Un-reverse the iterator if needed.
        if is_prev {
            self.reverse();
        }

        Range::new(anchor, head)
    }
}

fn is_word_boundary(a: char, b: char) -> bool {
    categorize_char(a) != categorize_char(b)
}

fn is_long_word_boundary(a: char, b: char) -> bool {
    match (categorize_char(a), categorize_char(b)) {
        (CharCategory::Word, CharCategory::Punctuation)
        | (CharCategory::Punctuation, CharCategory::Word) => false,
        (a, b) if a != b => true,
        _ => false,
    }
}

fn reached_target(target: WordMotionTarget, prev_ch: char, next_ch: char) -> bool {
    match target {
        WordMotionTarget::NextWordStart | WordMotionTarget::PrevWordEnd => {
            is_word_boundary(prev_ch, next_ch)
                && (char_is_line_ending(next_ch) || !next_ch.is_whitespace())
        }
        WordMotionTarget::NextWordEnd | WordMotionTarget::PrevWordStart => {
            is_word_boundary(prev_ch, next_ch)
                && (!prev_ch.is_whitespace() || char_is_line_ending(next_ch))
        }
        WordMotionTarget::NextLongWordStart | WordMotionTarget::PrevLongWordEnd => {
            is_long_word_boundary(prev_ch, next_ch)
                && (char_is_line_ending(next_ch) || !next_ch.is_whitespace())
        }
        WordMotionTarget::NextLongWordEnd | WordMotionTarget::PrevLongWordStart => {
            is_long_word_boundary(prev_ch, next_ch)
                && (!prev_ch.is_whitespace() || char_is_line_ending(next_ch))
        }
    }
}

#[cfg(test)]
mod tests {
    use ropey::Rope;

    use super::*;

    #[test]
    fn horizontal_moves_by_grapheme() {
        // "e\u{0301}" is two chars (e + combining acute) but one grapheme.
        let rope = Rope::from("ae\u{0301}b");
        let slice = rope.slice(..);

        let range = Range::point(0);
        let range = move_horizontally(slice, range, Direction::Forward, 1, Movement::Move);
        assert_eq!(range.head, 1);
        let range = move_horizontally(slice, range, Direction::Forward, 1, Movement::Move);
        assert_eq!(range.head, 3);
        let range = move_horizontally(slice, range, Direction::Backward, 1, Movement::Move);
        assert_eq!(range.head, 1);
    }

    #[test]
    fn horizontal_move_clamps_at_bounds() {
        let rope = Rope::from("ab");
        let slice = rope.slice(..);

        let range =
            move_horizontally(slice, Range::point(0), Direction::Backward, 5, Movement::Move);
        assert_eq!(range.head, 0);
        let range =
            move_horizontally(slice, Range::point(0), Direction::Forward, 5, Movement::Move);
        assert_eq!(range.head, 2);
    }

    #[test]
    fn vertical_move_clamps_cursor_to_shorter_line_but_remembers_column() {
        let rope = Rope::from("hello\nhi\nworld\n");
        let slice = rope.slice(..);

        // Start on the second 'l' (col 3) of "hello".
        let range = Range::point(3);
        let text_fmt = TextFormat::default();
        let mut annotations = TextAnnotations::default();
        let range = move_vertically(
            slice,
            range,
            Direction::Forward,
            1,
            Movement::Move,
            &text_fmt,
            &mut annotations,
        );
        // The cursor clamps to the end of the shorter "hi", but the stored
        // sticky column survives — the next jump to a wider line restores it.
        assert_eq!(range.cursor(slice), slice.line_to_char(1) + 2);
        assert_eq!(range.old_visual_position, Some(Position { row: 0, col: 3 }));

        let range = move_vertically(
            slice,
            range,
            Direction::Forward,
            1,
            Movement::Move,
            &text_fmt,
            &mut annotations,
        );
        // "world" is wider: column 3 restored.
        assert_eq!(range.cursor(slice), slice.line_to_char(2) + 3);
    }

    #[test]
    fn vertical_move_clamps_at_last_line() {
        let rope = Rope::from("one\ntwo");
        let slice = rope.slice(..);

        let text_fmt = TextFormat::default();
        let mut annotations = TextAnnotations::default();
        let range = move_vertically(
            slice,
            Range::point(0),
            Direction::Forward,
            10,
            Movement::Move,
            &text_fmt,
            &mut annotations,
        );
        assert_eq!(slice.char_to_line(range.cursor(slice)), 1);
    }

    /// Helix's `vertical_moves_jumping_column` test, ported: a wider → shorter →
    /// wider column-preserving round trip.
    #[test]
    fn vertical_move_preserves_sticky_column_across_lines() {
        let rope =
            Rope::from("Multiline\ntext sample\nwhich\nis merely alphabetic\nand whitespaced\n");
        let slice = rope.slice(..);
        let text_fmt = TextFormat::default();
        let mut annotations = TextAnnotations::default();

        // Cursor at (line 0, col 8) — end of "Multiline".
        let mut range = Range::point(slice.line_to_char(0) + 8);

        // Down 1: "text sample" is wider → col 8 preserved.
        range = move_vertically(
            slice,
            range,
            Direction::Forward,
            1,
            Movement::Move,
            &text_fmt,
            &mut annotations,
        );
        assert_eq!(range.cursor(slice), slice.line_to_char(1) + 8);

        // Down 1: "which" is shorter → clamp to col 5, sticky col still 8.
        range = move_vertically(
            slice,
            range,
            Direction::Forward,
            1,
            Movement::Move,
            &text_fmt,
            &mut annotations,
        );
        assert_eq!(range.cursor(slice), slice.line_to_char(2) + 5);
        assert_eq!(range.old_visual_position, Some(Position { row: 0, col: 8 }));

        // Down 1: "is merely alphabetic" is wider → col 8 restored.
        range = move_vertically(
            slice,
            range,
            Direction::Forward,
            1,
            Movement::Move,
            &text_fmt,
            &mut annotations,
        );
        assert_eq!(range.cursor(slice), slice.line_to_char(3) + 8);

        // Big jump up restores col 8 at the start.
        range = move_vertically(
            slice,
            range,
            Direction::Backward,
            999,
            Movement::Move,
            &text_fmt,
            &mut annotations,
        );
        assert_eq!(range.cursor(slice), slice.line_to_char(0) + 8);
    }

    /// A horizontal jump clears `old_visual_position` (via `put_cursor`'s
    /// `Range::new`/`Range::point`) so the next vertical motion starts fresh
    /// from the cursor's new column.
    #[test]
    fn vertical_move_uses_current_column_after_horizontal_jump() {
        let rope = Rope::from("hello\nhi\nworld\n");
        let slice = rope.slice(..);
        let text_fmt = TextFormat::default();
        let mut annotations = TextAnnotations::default();

        // Park at line 0, col 4, then jump down to build up a sticky col.
        let mut range = Range::point(4);
        range = move_vertically(
            slice,
            range,
            Direction::Forward,
            1,
            Movement::Move,
            &text_fmt,
            &mut annotations,
        );
        range = move_vertically(
            slice,
            range,
            Direction::Forward,
            1,
            Movement::Move,
            &text_fmt,
            &mut annotations,
        );
        assert_eq!(range.old_visual_position, Some(Position { row: 0, col: 4 }));

        // Horizontal jump clears the sticky col (put_cursor → Range::point).
        range = move_horizontally(slice, range, Direction::Backward, 1, Movement::Move);
        assert_eq!(range.old_visual_position, None);

        // Next vertical jump snaps to the new cursor col on the target line.
        // The cursor is now at line 2 col 3 ('l' of "world"); the visual
        // column is 3, and that becomes the requested sticky col for the
        // next jump. The cursor itself clamps to col 0 on the empty line 3.
        range = move_vertically(
            slice,
            range,
            Direction::Forward,
            1,
            Movement::Move,
            &text_fmt,
            &mut annotations,
        );
        assert_eq!(range.cursor(slice), slice.line_to_char(3));
        assert_eq!(range.old_visual_position, Some(Position { row: 0, col: 3 }));
    }

    /// Extend keeps the anchor and still stores the sticky column for the next jump.
    #[test]
    fn vertical_move_extend_records_sticky_column() {
        let rope = Rope::from("hello\nhi\nworld\n");
        let slice = rope.slice(..);
        let text_fmt = TextFormat::default();
        let mut annotations = TextAnnotations::default();

        // Cursor on 'o' of "hello" with extend behavior so anchor stays put.
        let range = Range::new(slice.line_to_char(0) + 4, slice.line_to_char(0) + 4);
        let range = move_vertically(
            slice,
            range,
            Direction::Forward,
            1,
            Movement::Extend,
            &text_fmt,
            &mut annotations,
        );
        // Anchor preserved at the original column.
        assert_eq!(range.anchor, slice.line_to_char(0) + 4);
        // Cursor clamps to the end of the shorter "hi".
        assert_eq!(range.cursor(slice), slice.line_to_char(1) + 2);
        // Sticky column tracks the *requested* column (4), not the clamped one
        // (2) — the next jump restores it when the target line is wider.
        assert_eq!(range.old_visual_position, Some(Position { row: 0, col: 4 }));
    }

    /// `move_vertically_visual` falls back to `move_vertically` when soft-wrap
    /// is off, so the two behave identically under the default config.
    #[test]
    fn move_vertically_visual_delegates_when_soft_wrap_disabled() {
        let rope = Rope::from("hello\nhi\nworld\n");
        let slice = rope.slice(..);
        let text_fmt = TextFormat::default();
        assert!(!text_fmt.soft_wrap);

        let mut a_annot = TextAnnotations::default();
        let mut b_annot = TextAnnotations::default();
        let range = Range::point(4);
        let lhs = move_vertically(
            slice,
            range,
            Direction::Forward,
            1,
            Movement::Move,
            &text_fmt,
            &mut a_annot,
        );
        let rhs = move_vertically_visual(
            slice,
            range,
            Direction::Forward,
            1,
            Movement::Move,
            &text_fmt,
            &mut b_annot,
        );
        assert_eq!(lhs, rhs);
    }

    /// Build a TextFormat with soft-wrap forced on at a given viewport width,
    /// using the default `wrap_indicator = " "` (one space). The editor's
    /// actual `wrap_indicator` is configurable separately; see the
    /// `test_visual_line_j_soft_wrap` integration test for the editor end.
    fn soft_wrap_fmt(width: u16) -> TextFormat {
        TextFormat { soft_wrap: true, viewport_width: width, ..TextFormat::default() }
    }

    /// Cursor at a wrapped visual row moves down one visual row at the same
    /// column when the next row sits inside the same logical line. The default
    /// wrap_indicator (`" "`) takes col 0 of each wrapped row, so chars start
    /// at col 1 — this test pins that accounting.
    #[test]
    fn move_vertically_visual_within_wrapped_line() {
        // 26 letters, viewport 12, default wrap_indicator " ". Visual layout:
        //   row 0: "abcdefghijkl"      (cols 0-11, 12 chars)
        //   row 1: " mnopqrstuvw"      (col 0 = wrap_ind, cols 1-11 = 11 chars)
        //   row 2: " xyz"              (col 0 = wrap_ind, cols 1-3  = 3 chars)
        // Cursor at 'n' (char 13, row 1 col 2). Forward 1 → row 2 col 2 = 'y'
        // (char 24). Sticky col resets to 2.
        let rope = Rope::from("abcdefghijklmnopqrstuvwxyz");
        let slice = rope.slice(..);
        let text_fmt = soft_wrap_fmt(12);
        assert!(text_fmt.soft_wrap);

        let mut range = Range::point(13);
        let mut annot = TextAnnotations::default();
        range = move_vertically_visual(
            slice,
            range,
            Direction::Forward,
            1,
            Movement::Move,
            &text_fmt,
            &mut annot,
        );
        assert_eq!(range.cursor(slice), 24);
        assert_eq!(range.old_visual_position, Some(Position { row: 0, col: 2 }));
    }

    /// Cursor on the last wrapped row of a logical line drops to the same
    /// visual column on the next line.
    #[test]
    fn move_vertically_visual_crosses_line_boundary() {
        // Line 0 = "abcdefghijklmnopqrstuvwxyz" wraps to rows 0,1,2 (with
        // wrap_ind at col 0 of each). Line 1 = "bcde\n" is short and fits on
        // row 3 starting at col 0 (no wrap_ind at line starts).
        let rope = Rope::from("abcdefghijklmnopqrstuvwxyz\nbcde\n");
        let slice = rope.slice(..);
        let text_fmt = soft_wrap_fmt(12);

        // Cursor at 'z' (char 25, row 2 col 3). Forward 1 → row 3 col 3 = 'e' (char 30).
        let mut range = Range::point(25);
        let mut annot = TextAnnotations::default();
        range = move_vertically_visual(
            slice,
            range,
            Direction::Forward,
            1,
            Movement::Move,
            &text_fmt,
            &mut annot,
        );
        assert_eq!(range.cursor(slice), 30);
    }

    /// Cursor backward by one visual row lands on the previous row at the
    /// same column.
    #[test]
    fn move_vertically_visual_backward_within_wrapped_line() {
        let rope = Rope::from("abcdefghijklmnopqrstuvwxyz");
        let slice = rope.slice(..);
        let text_fmt = soft_wrap_fmt(12);

        // Cursor at 'z' (char 25, row 2 col 3). Backward 1 → row 1 col 3 = 'o' (char 14).
        let mut range = Range::point(25);
        let mut annot = TextAnnotations::default();
        range = move_vertically_visual(
            slice,
            range,
            Direction::Backward,
            1,
            Movement::Move,
            &text_fmt,
            &mut annot,
        );
        assert_eq!(range.cursor(slice), 14);
    }

    #[test]
    fn next_word_start_selects_word_and_trailing_whitespace() {
        let rope = Rope::from("Hello world");
        let slice = rope.slice(..);

        let range = move_next_word_start(slice, Range::point(0), 1);
        // Selects "Hello " with the head at the start of "world".
        assert_eq!((range.anchor, range.head), (0, 6));
        assert_eq!(range.cursor(slice), 5);
    }

    #[test]
    fn next_word_start_stops_at_punctuation() {
        let rope = Rope::from("foo.bar");
        let slice = rope.slice(..);

        let range = move_next_word_start(slice, Range::point(0), 1);
        assert_eq!((range.anchor, range.head), (0, 3));
    }

    #[test]
    fn next_long_word_start_skips_punctuation() {
        let rope = Rope::from("foo.bar baz");
        let slice = rope.slice(..);

        let range = move_next_long_word_start(slice, Range::point(0), 1);
        assert_eq!((range.anchor, range.head), (0, 8));
    }

    #[test]
    fn next_word_end_selects_to_word_end() {
        let rope = Rope::from("Hello world");
        let slice = rope.slice(..);

        let range = move_next_word_end(slice, Range::point(0), 1);
        assert_eq!((range.anchor, range.head), (0, 5));
        assert_eq!(range.cursor(slice), 4);

        let range = move_next_word_end(slice, range, 1);
        assert_eq!(range.head, 11);
    }

    #[test]
    fn prev_word_start_selects_backwards() {
        let rope = Rope::from("Hello world");
        let slice = rope.slice(..);

        // Cursor on 'w' of "world".
        let range = move_prev_word_start(slice, Range::point(6), 1);
        assert_eq!(range.head, 0);
        assert!(range.anchor > range.head);
        assert_eq!(range.cursor(slice), 0);
    }

    #[test]
    fn word_motion_with_count_applies_repeatedly() {
        let rope = Rope::from("one two three four");
        let slice = rope.slice(..);

        let range = move_next_word_start(slice, Range::point(0), 3);
        // Head lands at the start of "four".
        assert_eq!(range.head, 14);
    }

    #[test]
    fn word_motion_clamps_at_document_end() {
        let rope = Rope::from("one two");
        let slice = rope.slice(..);

        let range = move_next_word_start(slice, Range::point(0), 10);
        assert_eq!(range.head, slice.len_chars());
    }

    #[test]
    fn word_motion_across_newlines() {
        let rope = Rope::from("one\ntwo");
        let slice = rope.slice(..);

        // First `w` stops before the line ending (helix semantics)...
        let range = move_next_word_start(slice, Range::point(0), 1);
        assert_eq!(range.head, 3);
        // ...and the next one skips the newline and selects "two".
        let range = move_next_word_start(slice, range, 1);
        assert_eq!((range.anchor, range.head), (4, 7));
    }

    #[test]
    fn goto_line_start_and_end() {
        let rope = Rope::from("first\nsecond\n");
        let slice = rope.slice(..);

        // Cursor on 'c' of "second".
        let range = Range::point(8);
        let range_start = goto_line_start(slice, range, Movement::Move);
        assert_eq!(range_start.cursor(slice), 6);

        let range_end = goto_line_end(slice, range, Movement::Move);
        // Last grapheme of "second" is 'd' at char 11.
        assert_eq!(range_end.cursor(slice), 11);
    }

    #[test]
    fn goto_first_nonwhitespace_skips_indent() {
        let rope = Rope::from("    indented\n");
        let slice = rope.slice(..);

        let range = goto_first_nonwhitespace(slice, Range::point(9), Movement::Move);
        assert_eq!(range.cursor(slice), 4);
    }

    #[test]
    fn goto_file_start_and_last_line() {
        let rope = Rope::from("one\ntwo\nthree\n");
        let slice = rope.slice(..);

        let range = goto_file_start(slice, Range::point(9), Movement::Move);
        assert_eq!(range.cursor(slice), 0);

        let range = goto_last_line(slice, Range::point(0), Movement::Move);
        // Trailing newline means the final blank line is skipped: land on "three".
        assert_eq!(range.cursor(slice), slice.line_to_char(2));
    }

    #[test]
    fn extend_line_below_selects_full_line_then_grows() {
        let rope = Rope::from("one\ntwo\nthree\n");
        let slice = rope.slice(..);

        let range = extend_line_below(slice, Range::point(1));
        assert_eq!((range.from(), range.to()), (0, 4));

        // Repeating extends one line further.
        let range = extend_line_below(slice, range);
        assert_eq!((range.from(), range.to()), (0, 8));
    }

    #[test]
    fn collapse_selection_returns_point_at_cursor() {
        let rope = Rope::from("Hello world");
        let slice = rope.slice(..);

        let range = move_next_word_start(slice, Range::point(0), 1);
        let collapsed = collapse_selection(slice, range);
        assert!(collapsed.is_empty());
        assert_eq!(collapsed.head, range.cursor(slice));
    }

    #[test]
    fn extend_to_line_bounds_covers_full_lines() {
        let rope = Rope::from("one\ntwo\nthree\n");
        let slice = rope.slice(..);

        // "wo" inside "two".
        let range = extend_to_line_bounds(slice, Range::new(5, 7));
        assert_eq!((range.from(), range.to()), (4, 8));

        // Direction is preserved for backwards ranges.
        let range = extend_to_line_bounds(slice, Range::new(7, 5));
        assert_eq!((range.from(), range.to()), (4, 8));
        assert_eq!(range.direction(), Direction::Backward);
    }

    #[test]
    fn shrink_to_line_bounds_drops_partial_lines() {
        let rope = Rope::from("one\ntwo\nthree\n");
        let slice = rope.slice(..);

        // From inside "one" to past "two"'s line ending: the partial first
        // line is dropped, "two\n" remains.
        let range = shrink_to_line_bounds(slice, Range::new(1, 8));
        assert_eq!((range.from(), range.to()), (4, 8));

        // From the start of "one" to inside "three": the partial last line
        // is dropped.
        let range = shrink_to_line_bounds(slice, Range::new(0, 10));
        assert_eq!((range.from(), range.to()), (0, 8));

        // A single-line range is left untouched.
        let range = shrink_to_line_bounds(slice, Range::new(5, 7));
        assert_eq!((range.from(), range.to()), (5, 7));
    }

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

    #[test]
    fn goto_line_end_newline_lands_on_line_ending() {
        let rope = Rope::from("first\nsecond\n");
        let slice = rope.slice(..);

        // Cursor on 'c' of "second"; End lands on the '\n' after "second".
        let range = goto_line_end_newline(slice, Range::point(8), Movement::Move);
        assert_eq!(range.cursor(slice), 12);
    }

    #[test]
    fn matching_bracket_jumps_both_ways_and_nests() {
        let rope = Rope::from("fn foo(bar, (baz))");
        let slice = rope.slice(..);

        // Outer '(' at 6 jumps to the outer ')' at 17.
        let range = goto_matching_bracket(slice, Range::point(6), Movement::Move);
        assert_eq!(range.cursor(slice), 17);
        // ...and back.
        let range = goto_matching_bracket(slice, range, Movement::Move);
        assert_eq!(range.cursor(slice), 6);

        // Inner '(' at 12 jumps to the inner ')' at 16.
        let range = goto_matching_bracket(slice, Range::point(12), Movement::Move);
        assert_eq!(range.cursor(slice), 16);

        // Not on a bracket: no-op.
        let range = goto_matching_bracket(slice, Range::point(0), Movement::Move);
        assert_eq!(range.cursor(slice), 0);
    }

    #[test]
    fn goto_line_is_one_based_and_clamps() {
        let rope = Rope::from("one\ntwo\nthree\n");
        let slice = rope.slice(..);

        let range = goto_line(slice, Range::point(0), 2, Movement::Move);
        assert_eq!(range.cursor(slice), 4);
        // Past the end: clamps to the last non-blank line.
        let range = goto_line(slice, Range::point(0), 99, Movement::Move);
        assert_eq!(range.cursor(slice), 8);
        // 0 behaves like 1.
        let range = goto_line(slice, Range::point(8), 0, Movement::Move);
        assert_eq!(range.cursor(slice), 0);
    }

    #[test]
    fn goto_column_is_one_based_and_clamps() {
        let rope = Rope::from("hello\nworld\n");
        let slice = rope.slice(..);

        let range = goto_column(slice, Range::point(1), 4, Movement::Move);
        assert_eq!(range.cursor(slice), 3);
        // Clamps to the line ending.
        let range = goto_column(slice, Range::point(1), 99, Movement::Move);
        assert_eq!(range.cursor(slice), 5);
    }

    #[test]
    fn skip_while_finds_first_non_matching_char() {
        let rope = Rope::from("  ab  ");
        let slice = rope.slice(..);

        assert_eq!(skip_while(slice, 0, |c| c.is_whitespace()), Some(2));
        assert_eq!(backwards_skip_while(slice, slice.len_chars(), |c| c.is_whitespace()), Some(4));
        // Everything matches: no boundary found.
        assert_eq!(skip_while(slice, 4, |c| c.is_whitespace()), None);
    }

    #[test]
    fn find_next_char_lands_on_the_char() {
        // h0 e1 l2 l3 o4 ' '5 w6 o7 r8 l9 d10
        let rope = Rope::from("hello world");
        let slice = rope.slice(..);

        let range = find_next_char(slice, Range::point(0), 'o', 1, Movement::Move);
        assert_eq!(range.cursor(slice), 4);
        // Count finds the nth occurrence.
        let range = find_next_char(slice, Range::point(0), 'o', 2, Movement::Move);
        assert_eq!(range.cursor(slice), 7);
        // Not found leaves the range untouched.
        let range = find_next_char(slice, Range::point(0), 'z', 1, Movement::Move);
        assert_eq!(range, Range::point(0));
    }

    #[test]
    fn find_next_char_skips_the_char_under_the_cursor() {
        let rope = Rope::from("oxo");
        let slice = rope.slice(..);
        // Cursor on the first 'o'; `f o` finds the *next* one, not itself.
        let range = find_next_char(slice, Range::point(0), 'o', 1, Movement::Move);
        assert_eq!(range.cursor(slice), 2);
    }

    #[test]
    fn find_till_char_stops_before_and_advances_on_repeat() {
        // a0 -1 b2 -3 c4 -5 d6
        let rope = Rope::from("a-b-c-d");
        let slice = rope.slice(..);

        let range = find_till_char(slice, Range::point(0), '-', 1, Movement::Move);
        assert_eq!(range.cursor(slice), 2); // just before the first '-'
        // Repeating from there advances to before the next '-' (does not stick).
        let range = find_till_char(slice, range, '-', 1, Movement::Move);
        assert_eq!(range.cursor(slice), 4);
    }

    #[test]
    fn find_prev_and_till_prev_char() {
        // h0 e1 l2 l3 o4 ' '5 w6 o7 r8 l9 d10
        let rope = Rope::from("hello world");
        let slice = rope.slice(..);

        // From 'd' (10), `F l` lands on the nearest earlier 'l' (9).
        let range = find_prev_char(slice, Range::point(10), 'l', 1, Movement::Move);
        assert_eq!(range.cursor(slice), 9);
        // `2 F l` skips to the 'l' at 3.
        let range = find_prev_char(slice, Range::point(10), 'l', 2, Movement::Move);
        assert_eq!(range.cursor(slice), 3);
        // `T h` lands just after the 'h' at 0.
        let range = till_prev_char(slice, Range::point(10), 'h', 1, Movement::Move);
        assert_eq!(range.cursor(slice), 1);
    }

    #[test]
    fn find_char_crosses_newlines_and_handles_multibyte() {
        let rope = Rope::from("ab\ncd");
        let slice = rope.slice(..);
        // a0 b1 \n2 c3 d4 — find crosses the line ending.
        let range = find_next_char(slice, Range::point(0), 'c', 1, Movement::Move);
        assert_eq!(range.cursor(slice), 3);

        // é is a single char; 'b' sits one past it.
        let rope = Rope::from("aéb");
        let slice = rope.slice(..);
        let range = find_next_char(slice, Range::point(0), 'b', 1, Movement::Move);
        assert_eq!(range.cursor(slice), 2);
    }

    #[test]
    fn find_char_extend_keeps_the_anchor() {
        let rope = Rope::from("hello");
        let slice = rope.slice(..);
        // Move collapses to a point at the old cursor then extends to the target.
        let range = find_next_char(slice, Range::point(0), 'l', 1, Movement::Extend);
        assert_eq!(range.anchor, 0);
        assert_eq!(range.cursor(slice), 2);
    }
}
