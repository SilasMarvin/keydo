use crate::buffer::BufferId;
use crate::window::ActiveWidget;
use crate::window::Window;
use crate::window::WindowId;

#[derive(Debug, Clone)]
pub struct WindowSnapshot {
    pub window_id: WindowId,
    pub window_size: (u16, u16),
    pub focused_widget: Option<ActiveWidget>,
    pub main_widget: Option<ActiveWidget>,
    pub active_buffer_id: Option<BufferId>,
}

impl WindowSnapshot {
    pub fn new(window: &Window) -> Self {
        let focused_widget =
            window.focus_stack.last().and_then(|id| window.active_widget(*id).ok());
        let main_widget =
            window.main_widget.as_ref().and_then(|(id, _)| window.active_widget(*id).ok());

        Self {
            window_id: window.id,
            window_size: (window.width, window.height),
            focused_widget,
            main_widget,
            active_buffer_id: window.active_buffer_id,
        }
    }
}
