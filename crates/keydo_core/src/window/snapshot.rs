use crate::buffer::BufferId;
use crate::tui::widget::WidgetId;
use crate::window::Window;
use crate::window::WindowId;

#[derive(Debug, Clone)]
pub struct WindowSnapshot {
    pub window_id: WindowId,
    pub window_size: (u16, u16),
    pub focused_widget_id: Option<WidgetId>,
    pub main_widget_id: Option<WidgetId>,
    pub active_buffer_id: Option<BufferId>,
}

impl WindowSnapshot {
    pub fn new(window: &Window) -> Self {
        Self {
            window_id: window.id,
            window_size: (window.width, window.height),
            focused_widget_id: window.focus_stack.last().copied(),
            main_widget_id: window.main_widget.as_ref().map(|(id, _)| *id),
            active_buffer_id: window.active_buffer_id,
        }
    }
}
