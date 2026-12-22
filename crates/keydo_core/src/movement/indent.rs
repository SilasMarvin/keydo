//! Pure helpers for indent / unindent edits.

use ropey::RopeSlice;

use crate::Tendril;
use crate::indent::IndentStyle;
use crate::indent::Indentation;
use crate::indent::leading_width;

/// Indent string to insert at the start of `line`, or `None` when the
/// line is blank (skipped by the editor method).
///
/// For `Spaces(width)` the string is trimmed to bring the line onto the
/// next tab-stop boundary, mirroring the alignment behavior of the
/// upstream editor.
pub(crate) fn indent_unit(
    slice: RopeSlice,
    line: usize,
    indentation: &Indentation,
    count: usize,
) -> Option<Tendril> {
    let is_blank = slice.line(line).chunks().all(|chunk| chunk.trim().is_empty());
    if is_blank {
        return None;
    }

    let mut unit: Tendril = Tendril::from(indentation.levels(count.max(1)));
    if let IndentStyle::Spaces(_) = indentation.style() {
        let column = leading_width(slice.line(line), 0, indentation.tab_columns());
        let offset = column % indentation.level_columns();
        let trimmed = unit.split_off(offset.min(unit.len()));
        unit = trimmed;
    }
    Some(unit)
}

/// Number of leading characters to delete from `line` so that up to
/// `count * level_width` visual columns of leading whitespace are removed.
/// `None` means the line is blank and is skipped.
pub(crate) fn unindent_leading_chars(
    slice: RopeSlice,
    line: usize,
    indentation: &Indentation,
    count: usize,
) -> Option<usize> {
    let is_blank = slice.line(line).chunks().all(|chunk| chunk.trim().is_empty());
    if is_blank {
        return None;
    }

    let tab_width = indentation.tab_columns();
    let target = count.max(1) * indentation.level_columns();
    let mut visual_width: usize = 0;
    let mut pos: usize = 0;
    for ch in slice.line(line).chars() {
        match ch {
            ' ' => visual_width += 1,
            '\t' => visual_width = (visual_width / tab_width + 1) * tab_width,
            _ => break,
        }
        pos += 1;
        if visual_width >= target {
            break;
        }
    }
    Some(pos)
}

#[cfg(test)]
mod tests {
    use ropey::Rope;

    use super::*;
    use crate::indent::IndentWidth;
    use crate::indent::TabWidth;

    const TABS: Indentation = Indentation::tabs(TabWidth::new(4).expect("1 to 16"));

    fn spaces(width: u8) -> Indentation {
        Indentation::spaces(IndentWidth::new(width).expect("1 to 16"))
            .with_tab_width(TabWidth::new(4).expect("1 to 16"))
    }

    fn slice(text: &str) -> RopeSlice<'static> {
        // Leak the rope to get a `'static` slice — fine in tests.
        let rope = Box::leak(Box::new(Rope::from_str(text)));
        rope.slice(..)
    }

    #[test]
    fn indent_tabs_inserts_count_tabs() {
        let s = slice("hello\n");
        assert_eq!(indent_unit(s, 0, &TABS, 1).unwrap(), "\t");
        assert_eq!(indent_unit(s, 0, &TABS, 3).unwrap(), "\t\t\t");
    }

    #[test]
    fn indent_spaces_aligned_line_gets_full_count_levels() {
        // Already at column 0: no trimming, full count levels inserted.
        let s = slice("hello\n");
        assert_eq!(indent_unit(s, 0, &spaces(4), 1).unwrap(), "    ");
        assert_eq!(indent_unit(s, 0, &spaces(4), 2).unwrap(), "        ");
    }

    #[test]
    fn indent_spaces_misaligned_line_is_aligned_then_indented() {
        // 2 leading spaces on a 4-column grid: 2 trimmed, 6 inserted;
        // total leading whitespace goes 2 -> 8 (2 indent levels).
        let s = slice("  hello\n");
        assert_eq!(indent_unit(s, 0, &spaces(4), 2).unwrap(), "      ");
    }

    #[test]
    fn indent_spaces_after_a_tab_aligns_by_columns() {
        // A 4-column tab then 2 spaces is 6 columns: 2 to the next stop, then a level.
        let s = slice("\t  hello\n");
        assert_eq!(indent_unit(s, 0, &spaces(4), 2).unwrap(), "      ");
        let s = slice("\thello\n");
        assert_eq!(indent_unit(s, 0, &spaces(4), 1).unwrap(), "    ");
    }

    #[test]
    fn indent_blank_line_returns_none() {
        let s = slice("\n");
        assert!(indent_unit(s, 0, &TABS, 1).is_none());
        let s = slice("   \n");
        assert!(indent_unit(s, 0, &TABS, 1).is_none());
    }

    #[test]
    fn indent_count_zero_is_treated_as_one() {
        let s = slice("hello\n");
        assert_eq!(indent_unit(s, 0, &TABS, 0).unwrap(), "\t");
    }

    #[test]
    fn unindent_spaces_removes_one_indent_level() {
        // 8 spaces, level_width 4, count 1: remove 4 spaces.
        let s = slice("    hello\n");
        assert_eq!(unindent_leading_chars(s, 0, &spaces(4), 1), Some(4));
    }

    #[test]
    fn unindent_count_multiplies_width() {
        // 8 spaces, count 2: remove all 8 spaces (8 visual cols = 2 levels).
        let s = slice("        hello\n");
        assert_eq!(unindent_leading_chars(s, 0, &spaces(4), 2), Some(8));
    }

    #[test]
    fn unindent_stops_at_first_non_whitespace() {
        // Only 2 leading spaces, count 1 (target 4): remove the 2 spaces
        // and stop.
        let s = slice("  hello\n");
        assert_eq!(unindent_leading_chars(s, 0, &spaces(4), 1), Some(2));
    }

    #[test]
    fn unindent_counts_tab_as_one_indent_level() {
        // Leading tab on a 4-col grid: stops after the tab.
        let s = slice("\thello\n");
        assert_eq!(unindent_leading_chars(s, 0, &spaces(4), 1), Some(1));
    }

    #[test]
    fn unindent_mixed_tabs_and_spaces_walks_visual_width() {
        // 2 spaces + 1 tab: 2 visual cols, then tab jumps to next
        // 4-col boundary (4 visual cols total). count=1, level_width=4:
        // stops after the tab.
        let s = slice("  \thello\n");
        assert_eq!(unindent_leading_chars(s, 0, &spaces(4), 1), Some(3));
    }

    #[test]
    fn unindent_no_leading_whitespace_returns_zero() {
        let s = slice("hello\n");
        assert_eq!(unindent_leading_chars(s, 0, &spaces(4), 1), Some(0));
    }

    #[test]
    fn unindent_blank_line_returns_none() {
        let s = slice("\n");
        assert!(unindent_leading_chars(s, 0, &spaces(4), 1).is_none());
        let s = slice("   \n");
        assert!(unindent_leading_chars(s, 0, &spaces(4), 1).is_none());
    }

    #[test]
    fn unindent_count_zero_is_treated_as_one() {
        let s = slice("    hello\n");
        assert_eq!(unindent_leading_chars(s, 0, &spaces(4), 0), Some(4));
    }

    #[test]
    fn unindent_per_level_width_comes_from_indent_style() {
        // Spaces(2) → level_width is 2, not the 4-wide tab grid.
        // 4 spaces = 2 levels; unindent count=1 removes one level (2 chars).
        let s = slice("    hello\n");
        assert_eq!(unindent_leading_chars(s, 0, &spaces(2), 1), Some(2));
    }
}
