//! Reshaping a selection: to whole lines, to its cursors, without the space around it, or one per
//! line.

use keydo_core::line_ending::get_line_ending;
use keydo_core::movement::skip_while;
use keydo_core::selection::Range;
use keydo_core::selection::Selection;
use ropey::RopeSlice;
use smallvec::SmallVec;

pub mod line_copy;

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

/// Trim surrounding whitespace from every range, preserving each range's
/// direction. Ranges that are empty or all whitespace are dropped; returns
/// `None` if that drops every range. The primary stays on a range that
/// overlaps the old primary, falling back to the last range.
pub fn trim_selections(text: RopeSlice, selection: &Selection) -> Option<Selection> {
    let ranges: SmallVec<[Range; 1]> = selection
        .iter()
        .filter_map(|range| {
            if range.is_empty() || range.slice(text).chars().all(|ch| ch.is_whitespace()) {
                return None;
            }
            let mut start = range.from();
            let mut end = range.to();
            start = skip_while(text, start, |x| x.is_whitespace()).unwrap_or(start);
            end = backwards_skip_while(text, end, |x| x.is_whitespace()).unwrap_or(end);
            Some(Range::new(start, end).with_direction(range.direction()))
        })
        .collect();

    if ranges.is_empty() {
        return None;
    }
    let primary = selection.primary();
    let idx = ranges.iter().position(|range| range.overlaps(&primary)).unwrap_or(ranges.len() - 1);
    Some(Selection::new(ranges, idx))
}

/// Splits at line endings into forward ranges, with the first range primary.
pub fn split_on_newline(text: RopeSlice, selection: &Selection) -> Selection {
    let mut result = SmallVec::with_capacity(selection.len());

    for sel in selection {
        // Special case: zero-width selection.
        if sel.from() == sel.to() {
            result.push(*sel);
            continue;
        }

        let sel_start = sel.from();
        let sel_end = sel.to();

        let mut start = sel_start;

        for line in sel.slice(text).lines() {
            let Some(line_ending) = get_line_ending(&line) else {
                break;
            };
            let line_end = start + line.len_chars();
            result.push(Range::new(start, line_end - line_ending.len_chars()));
            start = line_end;
        }

        if start < sel_end {
            result.push(Range::new(start, sel_end));
        }
    }

    Selection::new(result, 0)
}

/// Index one past the last char before `pos` that fails `fun`, scanning
/// backwards, or `None` if every char back to the document start matches.
fn backwards_skip_while<F>(slice: RopeSlice, pos: usize, fun: F) -> Option<usize>
where
    F: Fn(char) -> bool,
{
    let mut chars_starting_from_next = slice.chars_at(pos);
    let mut backwards = std::iter::from_fn(|| chars_starting_from_next.prev()).enumerate();
    backwards.find_map(|(i, c)| if !fun(c) { Some(pos.saturating_sub(i)) } else { None })
}

#[cfg(test)]
mod tests {
    use keydo_core::movement::Direction;
    use ropey::Rope;
    use smallvec::smallvec;

    use super::*;

    #[test]
    fn extend_line_below_selects_full_line_then_grows() {
        let rope = Rope::from("one\ntwo\nthree\n");
        let slice = rope.slice(..);

        let range = extend_line_below(slice, Range::point(1), 1);
        assert_eq!((range.from(), range.to()), (0, 4));

        // Repeating extends one line further.
        let range = extend_line_below(slice, range, 1);
        assert_eq!((range.from(), range.to()), (0, 8));
    }

    #[test]
    fn extend_line_below_with_a_count_matches_repeating_it() {
        let rope = Rope::from("one\ntwo\nthree\nfour\nfive");
        let slice = rope.slice(..);

        for start in [Range::point(1), Range::new(0, 4), Range::new(2, 6), Range::new(6, 2)] {
            let mut repeated = start;
            for count in 1..=7 {
                repeated = extend_line_below(slice, repeated, 1);
                assert_eq!(extend_line_below(slice, start, count), repeated, "{start:?} x{count}");
            }
        }
    }

    #[test]
    fn collapse_selection_returns_point_at_cursor() {
        let rope = Rope::from("Hello world");
        let slice = rope.slice(..);

        let range = Range::new(0, 6);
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
    fn trimming_drops_the_space_around_and_blank_ranges() {
        let text = Rope::from("  hello  world  ");
        let slice = text.slice(..);

        // Surrounding whitespace is trimmed; internal whitespace is kept.
        let selection = Selection::single(0, 16);
        let result = trim_selections(slice, &selection).unwrap();
        assert_eq!(result.ranges(), &[Range::new(2, 14)]);

        // Range direction is preserved.
        let selection = Selection::single(16, 0);
        let result = trim_selections(slice, &selection).unwrap();
        assert_eq!(result.ranges(), &[Range::new(14, 2)]);

        // Empty and all-whitespace ranges are dropped; dropping every range
        // yields None.
        assert!(trim_selections(slice, &Selection::single(0, 2)).is_none());
        assert!(trim_selections(slice, &Selection::point(4)).is_none());

        // Whitespace-only ranges are dropped from multi-range selections and
        // the primary follows an overlapping survivor.
        let selection =
            Selection::new(smallvec![Range::new(0, 7), Range::new(7, 9), Range::new(9, 16)], 2);
        let result = trim_selections(slice, &selection).unwrap();
        assert_eq!(result.ranges(), &[Range::new(2, 7), Range::new(9, 14)]);
        assert_eq!(result.primary_index(), 1);
    }

    #[test]
    fn a_split_leaves_out_the_line_endings() {
        let text = Rope::from("one\r\n\ntwo\nthree");
        let split = |from, to| {
            let split = split_on_newline(text.slice(..), &Selection::single(from, to));
            split.iter().map(|range| (range.anchor, range.head)).collect::<Vec<_>>()
        };
        assert_eq!(split(1, 12), [(1, 3), (5, 5), (6, 9), (10, 12)]);
        assert_eq!(split(12, 7), [(7, 9), (10, 12)]);
        assert_eq!(split(2, 2), [(2, 2)]);
    }
}
