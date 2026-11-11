//! The walk a frame draws its text from, and the cells that walk puts the text in.
//!
//! Render and [`Document::with_shown`](super::Document::with_shown) both go through
//! [`VisibleText`] and [`shown_at`], so what one says is on screen is what the other draws.

use ratatui::layout::Rect;
use ropey::RopeSlice;

use crate::position::Position;
use crate::position::visual_offset_from_block;
use crate::tui::widget::document::ViewPosition;
use crate::tui::widget::document::formatter::DocumentFormatter;
use crate::tui::widget::document::formatter::FormattedGrapheme;
use crate::tui::widget::document::formatter::TextFormat;
use crate::tui::widget::document::text_annotation::TextAnnotations;

/// The part of the laid-out text a view shows.
#[derive(Debug, Clone, Copy)]
pub(super) struct Viewport {
    pub(super) area: Rect,
    /// Rows and columns scrolled past.
    pub(super) offset: Position,
}

impl Viewport {
    pub(super) fn new(area: Rect, view: ViewPosition) -> Self {
        Self { area, offset: Position::new(view.vertical_offset, view.horizontal_offset) }
    }

    /// The cell a grapheme at `position` starts in, if that is in view.
    pub(super) fn cell_at(&self, position: Position) -> Option<ratatui::layout::Position> {
        let row = position.row.checked_sub(self.offset.row)?;
        let col = position.col.checked_sub(self.offset.col)?;
        let (row, col) = (u16::try_from(row).ok()?, u16::try_from(col).ok()?);
        (row < self.area.height && col < self.area.width)
            .then(|| ratatui::layout::Position { x: self.area.x + col, y: self.area.y + row })
    }
}

/// A grapheme of the text and where a frame shows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Shown {
    /// The grapheme's first char. The end of the text is shown too, as a grapheme of no chars.
    pub char_idx: usize,
    /// The cell its first column is in.
    pub cell: ratatui::layout::Position,
    /// The columns it takes, which can run past the view's right edge.
    pub width: u16,
}

/// Where `viewport` shows `grapheme`, if it is a grapheme of the text whose first column is in
/// view.
pub(super) fn shown_at(grapheme: &FormattedGrapheme, viewport: &Viewport) -> Option<Shown> {
    if grapheme.is_virtual() {
        return None;
    }
    let cell = viewport.cell_at(grapheme.visual_pos)?;
    let width = u16::try_from(grapheme.width()).unwrap_or(u16::MAX);
    Some(Shown { char_idx: grapheme.char_idx, cell, width })
}

/// The graphemes a frame walks, in the order it draws them: every one from the view anchor's row
/// down to the viewport's last row. Rows are counted from the anchor's row, so the ones before
/// [`Viewport::offset`]'s are above the view.
///
/// No other walk over `annotations` may start while this one is alive.
pub(super) struct VisibleText<'t> {
    formatter: DocumentFormatter<'t>,
    block_start: usize,
    /// The anchor's row, counted from the start of its block.
    first_row: usize,
    /// The first row past the viewport.
    end_row: usize,
    rows_end: Option<usize>,
    stopped: bool,
}

impl<'t> VisibleText<'t> {
    pub(super) fn new(
        doc: RopeSlice<'t>,
        text_fmt: &'t TextFormat,
        annotations: &'t TextAnnotations,
        view: ViewPosition,
        height: u16,
    ) -> Self {
        let first_row =
            visual_offset_from_block(doc, view.anchor, view.anchor, text_fmt, annotations).0.row;
        let formatter =
            DocumentFormatter::new_at_prev_checkpoint(doc, text_fmt, annotations, view.anchor);
        Self {
            block_start: formatter.next_char_pos(),
            formatter,
            first_row,
            end_row: view.vertical_offset + height as usize,
            rows_end: None,
            stopped: false,
        }
    }

    /// The first char the walk covers.
    pub(super) fn block_start(&self) -> usize {
        self.block_start
    }

    /// The row of the grapheme the walk stopped at, when it stopped past the viewport and not at
    /// the end of the text.
    pub(super) fn rows_end(&self) -> Option<usize> {
        self.rows_end
    }
}

impl<'t> Iterator for VisibleText<'t> {
    type Item = FormattedGrapheme<'t>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.stopped {
            return None;
        }
        loop {
            let Some(mut grapheme) = self.formatter.next() else {
                self.stopped = true;
                return None;
            };
            if grapheme.visual_pos.row < self.first_row {
                continue;
            }
            grapheme.visual_pos.row -= self.first_row;
            if grapheme.visual_pos.row >= self.end_row {
                self.rows_end = Some(grapheme.visual_pos.row);
                self.stopped = true;
                return None;
            }
            return Some(grapheme);
        }
    }
}
