use parking_lot::RwLock;
use ratatui::layout::Rect;
use ratatui::text::Span;
use ropey::RopeSlice;

use crate::buffer::BufferId;
use crate::context::Ctx;
use crate::context::InWindow;
use crate::extensions::Extensions;
use crate::mark::store::MarkStore;
use crate::mode::ModeId;

pub struct GutterItem {
    pub order: i32,
    pub span: Span<'static>,
}

/// One column of marks beside the text. Reads only: it is asked while a frame is drawn and
/// whenever something needs to know how wide the text is.
pub trait GutterRenderer: Send + Sync {
    fn enabled(&self, _ctx: &GutterContext<'_>) -> bool {
        true
    }

    fn width(&self, ctx: &GutterContext<'_>) -> u16;

    fn on_line(
        &self,
        render_ctx: Ctx<'_, InWindow>,
        gutter_ctx: &GutterContext<'_>,
        line_ctx: &GutterLineContext,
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

    /// Which gutters have something to show in `ctx`, and the columns they take together.
    pub fn active(&self, ctx: &GutterContext<'_>) -> ActiveGutters {
        let mut total_width = 0u16;
        let active = self
            .gutters
            .read()
            .iter()
            .map(|renderer| {
                let width = if renderer.enabled(ctx) { renderer.width(ctx) } else { 0 };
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

#[derive(Clone, Copy, Debug)]
pub struct GutterLineContext {
    pub doc_line: usize,
    pub visual_line: u16,
    pub is_virtual: bool,
    pub is_soft_wrapped: bool,
    pub is_first_visual_line: bool,
    pub has_cursor: bool,
    pub is_selected: bool,
    pub cursor_doc_line: usize,
}

/// What a gutter's width and marks may depend on.
#[derive(Clone, Copy)]
pub struct GutterContext<'a> {
    pub buffer_id: BufferId,
    pub rope: RopeSlice<'a>,
    /// Marks for this buffer. The caller holds the buffer's read lock, so a renderer that locked
    /// it again would deadlock behind any queued writer.
    pub marks: &'a MarkStore,
    /// Per-buffer state bag, for the same reason.
    pub buffer_ext: &'a Extensions,
    /// Per-view state bag.
    pub view_ext: &'a Extensions,
    /// Where the document is drawn, gutter included.
    pub area: Rect,
    pub doc_line_count: usize,
    pub line_number_offset: usize,
    /// The mode of the widget the document is drawn in; `None` for one that takes no keys.
    pub mode: Option<ModeId>,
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
