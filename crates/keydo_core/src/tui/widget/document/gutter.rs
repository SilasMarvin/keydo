use parking_lot::RwLock;
use ratatui::layout::Rect;
use ratatui::text::Span;
use ropey::RopeSlice;

use crate::buffer::BufferId;
use crate::extensions::Extensions;
use crate::mark::store::MarkStore;
use crate::mode::ModeId;
use crate::tui::widget::ViewContext;
use crate::tui::widget::document::ViewPosition;

pub struct GutterItem {
    pub order: i32,
    pub span: Span<'static>,
}

pub trait GutterRenderer: Send + Sync {
    fn enabled(&self, _render_ctx: &ViewContext, _ctx: &GutterContext<'_>) -> bool {
        true
    }

    fn width(&self, ctx: &GutterContext<'_>) -> u16;

    fn on_line(
        &mut self,
        render_ctx: &ViewContext,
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

    pub fn begin_frame<'a>(
        &'a self,
        render_ctx: &ViewContext,
        ctx: &GutterContext<'_>,
    ) -> GutterFrame<'a> {
        let guard = self.gutters.write();
        let mut active = Vec::with_capacity(guard.len());
        let mut total_width = 0u16;
        for renderer in guard.iter() {
            if renderer.enabled(render_ctx, ctx) {
                let width = renderer.width(ctx);
                if width > 0 {
                    total_width = total_width.saturating_add(width);
                    active.push(true);
                } else {
                    active.push(false);
                }
            } else {
                active.push(false);
            }
        }
        GutterFrame { guard, active, total_width }
    }
}

impl Default for GlobalGutterRegistry {
    fn default() -> Self {
        Self::new()
    }
}

pub struct GutterFrame<'a> {
    guard: parking_lot::RwLockWriteGuard<'a, Vec<Box<dyn GutterRenderer>>>,
    active: Vec<bool>,
    total_width: u16,
}

impl GutterFrame<'_> {
    pub fn total_width(&self) -> u16 {
        self.total_width
    }

    pub fn for_each_active_mut<F>(&mut self, mut f: F)
    where
        F: FnMut(&mut dyn GutterRenderer),
    {
        for (renderer, is_active) in self.guard.iter_mut().zip(self.active.iter().copied()) {
            if is_active {
                f(renderer.as_mut());
            }
        }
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

#[derive(Clone, Copy)]
pub struct GutterContext<'a> {
    pub buffer_id: BufferId,
    pub rope: RopeSlice<'a>,
    /// Marks for this buffer. Render holds the buffer's read lock for the whole frame, so a
    /// renderer that locked it again would deadlock behind any queued writer.
    pub marks: &'a MarkStore,
    /// Per-buffer state bag, for the same reason.
    pub buffer_ext: &'a Extensions,
    /// Per-view state bag.
    pub view_ext: &'a Extensions,
    pub area: Rect,
    pub text_area: Rect,
    pub view_position: ViewPosition,
    pub doc_line_count: usize,
    pub line_number_offset: usize,
    pub mode: ModeId,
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
