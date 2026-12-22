use ratatui::buffer::Buffer;
use ratatui::style::Style;
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

mod sealed {
    pub trait Sealed {}
}

impl sealed::Sealed for Buffer {}

pub trait BufferExt: sealed::Sealed {
    fn in_bounds(&self, x: u16, y: u16) -> bool;

    #[allow(clippy::too_many_arguments)]
    fn set_string_truncated(
        &mut self,
        x: u16,
        y: u16,
        string: &str,
        width: usize,
        style: impl Fn(usize) -> Style, // Map a grapheme's string offset to a style
        ellipsis: bool,
        truncate_start: bool,
    ) -> (u16, u16);
}

impl BufferExt for Buffer {
    /// Tells whether the global (x, y) coordinates are inside the Buffer's area.
    ///
    /// Global coordinates are offset by the Buffer's area offset (`x`/`y`).
    fn in_bounds(&self, x: u16, y: u16) -> bool {
        x >= self.area.left()
            && x < self.area.right()
            && y >= self.area.top()
            && y < self.area.bottom()
    }

    /// Fit whole graphemes in the available cells. Return the first column after the text.
    #[allow(clippy::too_many_arguments)]
    fn set_string_truncated(
        &mut self,
        x: u16,
        y: u16,
        string: &str,
        width: usize,
        style: impl Fn(usize) -> Style, // Map a grapheme's string offset to a style
        ellipsis: bool,
        truncate_start: bool,
    ) -> (u16, u16) {
        if !self.in_bounds(x, y) || width == 0 {
            return (x, y);
        }

        let available = width.min(usize::from(self.area.right() - x));
        let truncated = string.width() > available;
        let marker = ellipsis && truncated;
        let limit = available - usize::from(marker);
        let mut first = 0;
        if truncate_start && truncated {
            let mut remaining = limit;
            first = string.len();
            for (offset, grapheme) in string.grapheme_indices(true).rev() {
                let Some(rest) = remaining.checked_sub(grapheme.width()) else { break };
                remaining = rest;
                first = offset;
            }
        }

        let start = self.index_of(x, y);
        let row = &mut self.content[start..start + available];
        let mut written = 0;
        if marker && truncate_start {
            row[0].set_symbol("…");
            written += 1;
        }
        let end = written + limit;
        for (offset, grapheme) in string[first..].grapheme_indices(true) {
            let width = grapheme.width();
            if width == 0 {
                continue;
            }
            if width > end - written {
                break;
            }
            row[written].set_symbol(grapheme).set_style(style(first + offset));
            for hidden in &mut row[written + 1..written + width] {
                hidden.reset();
            }
            written += width;
        }
        if marker && !truncate_start {
            row[written].set_symbol("…");
            written += 1;
        }
        (x + written as u16, y)
    }
}

#[cfg(test)]
mod tests {
    use ratatui::layout::Rect;

    use super::*;

    #[test]
    fn truncation_stays_within_the_last_row_and_only_marks_clipped_text() {
        for (text, width, from_start, expected) in [
            ("abcd", 4, false, "abcd"),
            ("abcd", 4, true, "abcd"),
            ("abcde", 10, false, "abc…"),
            ("abcde", 10, true, "…cde"),
            ("界", 1, true, "…"),
            ("界", 1, false, "…"),
        ] {
            let mut buffer = Buffer::empty(Rect::new(5, 6, 4, 1));
            let end = buffer.set_string_truncated(
                5,
                6,
                text,
                width,
                |_| Style::default(),
                true,
                from_start,
            );
            assert_eq!(end, (5 + expected.width() as u16, 6));
            let drawn: String = buffer.content.iter().map(|cell| cell.symbol()).collect();
            assert_eq!(drawn.trim_end(), expected);
        }
    }

    #[test]
    fn a_wide_suffix_clears_its_hidden_cell_and_keeps_original_style_offsets() {
        let mut buffer = Buffer::empty(Rect::new(0, 0, 3, 1));
        buffer.set_string(0, 0, "old", Style::default());
        let end = buffer.set_string_truncated(
            0,
            0,
            "ab界",
            3,
            |offset| {
                assert_eq!(offset, 2);
                Style::default()
            },
            true,
            true,
        );
        assert_eq!(end, (3, 0));
        assert_eq!(buffer[(0, 0)].symbol(), "…");
        assert_eq!(buffer[(1, 0)].symbol(), "界");
        assert_eq!(buffer[(2, 0)].symbol(), " ");
    }
}
