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
mod tests;
