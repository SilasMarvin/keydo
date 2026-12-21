use parking_lot::RwLock;
use ratatui::layout::Rect;
use ratatui::text::Span;

use crate::buffer::core::Buffer;
use crate::context::Ctx;
use crate::context::Global;
use crate::mode::ModeId;
use crate::tui::widget::document::provider::DocumentView;

pub struct GutterItem {
    pub order: i32,
    pub span: Span<'static>,
}

/// One column of marks beside the text. Reads only: it is asked while a frame is drawn and
/// whenever something needs to know how wide the text is. See [`provider`](super::provider)
/// for what it must not do.
pub trait GutterRenderer: Send + Sync {
    fn enabled(&self, _ctx: Ctx<'_, Global>, _doc: DocumentView<'_>, _lines: &GutterLines) -> bool {
        true
    }

    fn width(&self, ctx: Ctx<'_, Global>, doc: DocumentView<'_>, lines: &GutterLines) -> u16;

    fn on_line(
        &self,
        ctx: Ctx<'_, Global>,
        doc: DocumentView<'_>,
        lines: &GutterLines,
        line: &GutterLine,
        items: &mut Vec<GutterItem>,
    );
}

pub struct GlobalGutterRegistry {
    gutters: RwLock<Vec<Box<dyn GutterRenderer>>>,
}

impl GlobalGutterRegistry {
    pub fn new() -> Self {
        Self { gutters: RwLock::new(Vec::new()) }
    }

    pub fn register(&self, renderer: Box<dyn GutterRenderer>) {
        let mut gutters = self.gutters.write();
        gutters.push(renderer);
    }

    /// Which gutters have something to show, and the columns they take together.
    pub fn active(
        &self,
        ctx: Ctx<'_, Global>,
        doc: DocumentView<'_>,
        lines: &GutterLines,
    ) -> ActiveGutters {
        let mut total_width = 0u16;
        let active = self
            .gutters
            .read()
            .iter()
            .map(|renderer| {
                let enabled = renderer.enabled(ctx, doc, lines);
                let width = if enabled { renderer.width(ctx, doc, lines) } else { 0 };
                total_width = total_width.saturating_add(width);
                width > 0
            })
            .collect();
        ActiveGutters { active, total_width }
    }

    /// Asks each gutter `active` names, in the order they were registered.
    pub fn for_each(&self, active: &ActiveGutters, mut f: impl FnMut(&dyn GutterRenderer)) {
        let gutters = self.gutters.read();
        for (renderer, _) in gutters.iter().zip(&active.active).filter(|(_, active)| **active) {
            f(renderer.as_ref());
        }
    }
}

impl Default for GlobalGutterRegistry {
    fn default() -> Self {
        Self::new()
    }
}

/// The gutters of a [`GlobalGutterRegistry`] with something to show, as it was asked.
pub struct ActiveGutters {
    active: Vec<bool>,
    total_width: u16,
}

impl ActiveGutters {
    /// The columns they take together.
    pub fn total_width(&self) -> u16 {
        self.total_width
    }
}

/// One row of the gutter.
#[derive(Clone, Copy, Debug)]
#[non_exhaustive]
pub struct GutterLine {
    pub doc_line: usize,
    pub visual_line: u16,
    pub is_virtual: bool,
    pub is_soft_wrapped: bool,
    pub is_first_visual_line: bool,
    pub has_cursor: bool,
    pub is_selected: bool,
    pub cursor_doc_line: usize,
}

impl GutterLine {
    /// The first row of document line `doc_line`, with the cursor on `cursor_doc_line`.
    #[cfg(any(test, feature = "test-support"))]
    pub fn for_test(doc_line: usize, cursor_doc_line: usize) -> Self {
        GutterLine {
            doc_line,
            visual_line: 0,
            is_virtual: false,
            is_soft_wrapped: false,
            is_first_visual_line: true,
            has_cursor: doc_line == cursor_doc_line,
            is_selected: false,
            cursor_doc_line,
        }
    }
}

/// The rows a gutter is asked about, as one paint sees them.
#[derive(Clone, Copy, Debug)]
#[non_exhaustive]
pub struct GutterLines {
    /// Where the document is drawn, gutter included.
    pub area: Rect,
    pub line_count: usize,
    /// Added to a line's index to number it.
    pub line_number_offset: usize,
    /// The mode of the widget the document is drawn in; `None` for one that takes no keys.
    pub mode: Option<ModeId>,
}

impl GutterLines {
    pub(crate) fn new(buffer: &Buffer, area: Rect, mode: Option<ModeId>) -> Self {
        GutterLines {
            area,
            line_count: buffer.rope.len_lines(),
            line_number_offset: buffer.line_number_offset(),
            mode,
        }
    }

    /// `buffer`'s lines drawn in `area` by a widget in `mode`.
    #[cfg(any(test, feature = "test-support"))]
    pub fn for_test(buffer: &Buffer, area: Rect, mode: Option<ModeId>) -> Self {
        Self::new(buffer, area, mode)
    }
}

pub fn split_gutter_area(area: Rect, gutter_width: u16) -> (Rect, Rect) {
    let gutter_width = gutter_width.min(area.width);
    let gutter_area = Rect::new(area.x, area.y, gutter_width, area.height);
    let text_area = Rect::new(
        area.x + gutter_width,
        area.y,
        area.width.saturating_sub(gutter_width),
        area.height,
    );
    (gutter_area, text_area)
}
