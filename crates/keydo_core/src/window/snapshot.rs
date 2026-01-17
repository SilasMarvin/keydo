use crate::buffer::BufferId;
use crate::window::ActiveWidget;
use crate::window::Window;
use crate::window::WindowId;

#[derive(Clone)]
pub struct WindowSnapshot {
    pub window_id: WindowId,
    pub window_size: (u16, u16),
    pub focused_widget: ActiveWidget,
    pub main_widget: ActiveWidget,
    pub active_buffer_id: Option<BufferId>,
}

impl WindowSnapshot {
    pub fn new(window: &Window) -> Self {
        let focused_widget = window.focused_widget();
        let main_widget = window.main_widget_info();

        Self {
            window_id: window.id,
            window_size: (window.width, window.height),
            focused_widget,
            main_widget,
            active_buffer_id: window.active_buffer_id,
        }
    }
}
