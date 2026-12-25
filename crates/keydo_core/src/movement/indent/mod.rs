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
mod tests;
