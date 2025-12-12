use std::any::Any;

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;

use crate::buffer::BufferMap;

// TODO: add an events mod with Closed, Opened (or better names if possible)
// These will be broadcasted from the window automatically

pub type WidgetId = u64;

pub struct WidgetContext<'a> {
    pub buffers: &'a mut BufferMap,
}

impl<'a> WidgetContext<'a> {
    pub fn new(buffers: &'a mut BufferMap) -> Self {
        Self { buffers }
    }
}

pub enum DockPosition {
    Top,
    Bottom,
    Left,
    Right,
}

pub struct DockedWidget {
    pub widget: Box<dyn KeydoWidget>,
    pub position: DockPosition,
    pub size: u16,    // Determines width / height following DockerPosition
    pub priority: u8, // Determines order (e.g., outer bar vs inner bar)
}

impl DockedWidget {
    pub fn new(
        widget: Box<dyn KeydoWidget>,
        position: DockPosition,
        size: u16,
        priority: u8,
    ) -> Self {
        Self { widget, position, size, priority }
    }
}

pub struct FloatingWidget {
    pub widget: Box<dyn KeydoWidget>,
    pub z_index: u8,
    // Calculate position relative to screen
    pub area_calc: Box<dyn Fn(Rect) -> Rect + Send + Sync + 'static>,
}

pub trait KeydoWidget: Any + Send + Sync + 'static {
    fn render(&self, area: Rect, buf: &mut Buffer, ctx: &mut WidgetContext);
}
