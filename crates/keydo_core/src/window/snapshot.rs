use ahash::AHashMap;

use crate::buffer::BufferId;
use crate::mode::ModeId;
use crate::tui::widget::DockedEntry;
use crate::tui::widget::FloatingEntry;
use crate::window::ActiveWidget;
use crate::window::FocusId;
use crate::window::Window;
use crate::window::WindowId;

#[derive(Clone)]
pub struct WindowSnapshot {
    pub window_id: WindowId,
    pub origin_window_id: WindowId,
    pub window_size: (u16, u16),
    pub focused_widget: ActiveWidget,
    pub main_widget: ActiveWidget,
    pub active_buffer_id: Option<BufferId>,
    focusable_modes: AHashMap<FocusId, ModeId>,
}

// TODO: This focusable_modes AHashMap is cope for a larger problem where we have stale updates
// when working with staged operations.
impl WindowSnapshot {
    pub fn new(window: &Window) -> Self {
        let focused_widget = window.focused_widget();
        let main_widget = window.main_widget_info();
        let mut focusable_modes = AHashMap::default();
        focusable_modes.insert(window.main_focus_id(), main_widget.mode);

        for (id, docked) in window.docked_widgets.iter() {
            if let DockedEntry::Focus(entry) = &docked.widget {
                focusable_modes.insert(FocusId::new(*id), entry.modes.current());
            }
        }

        for (id, floating) in window.floating_widgets.iter() {
            if let FloatingEntry::Focus(entry) = &floating.widget {
                focusable_modes.insert(FocusId::new(*id), entry.modes.current());
            }
        }

        Self {
            window_id: window.id,
            origin_window_id: window.origin_window_id,
            window_size: (window.width, window.height),
            focused_widget,
            main_widget,
            active_buffer_id: window.active_buffer_id,
            focusable_modes,
        }
    }

    pub(crate) fn mode_for(&self, focus_id: FocusId) -> Option<ModeId> {
        self.focusable_modes.get(&focus_id).copied()
    }

    pub(crate) fn insert_mode(&mut self, focus_id: FocusId, mode: ModeId) {
        self.focusable_modes.insert(focus_id, mode);
    }

    pub(crate) fn remove_mode(&mut self, focus_id: FocusId) {
        self.focusable_modes.remove(&focus_id);
    }
}
