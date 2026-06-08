use ahash::AHashMap;

use crate::buffer::BufferId;
use crate::keymap::PendingKeysSnapshot;
use crate::mode::ModeId;
use crate::mode::ModeStack;
use crate::tui::widget::DockedEntry;
use crate::tui::widget::FloatingEntry;
use crate::window::ActiveWidget;
use crate::window::FocusId;
use crate::window::Window;
use crate::window::WindowId;

#[derive(Clone)]
pub struct WindowSnapshot {
    pub id: WindowId,
    pub origin: crate::window::OriginContext,
    pub window_size: (u16, u16),
    pub focused_widget: ActiveWidget,
    pub main_widget: ActiveWidget,
    pub active_buffer_id: Option<BufferId>,
    pub pending_keys: PendingKeysSnapshot,
    focusable_modes: AHashMap<FocusId, ModeStack>,
}

// TODO: This focusable_modes AHashMap is cope for a larger problem where we have stale updates
// when working with staged operations.
impl WindowSnapshot {
    pub fn new(window: &Window, pending_keys: PendingKeysSnapshot) -> Self {
        let focused_widget = window.focused_widget();
        let main_widget = window.main_widget_info();
        let mut focusable_modes = AHashMap::default();
        focusable_modes.insert(window.main_focus_id(), ModeStack::new(main_widget.mode));

        for (id, docked) in window.docked_widgets.iter() {
            if let DockedEntry::Focus(entry) = &docked.widget {
                focusable_modes.insert(FocusId::new(*id), entry.modes.clone());
            }
        }

        for (id, floating) in window.floating_widgets.iter() {
            if let FloatingEntry::Focus(entry) = &floating.widget {
                focusable_modes.insert(FocusId::new(*id), entry.modes.clone());
            }
        }

        Self {
            id: window.id,
            origin: window.origin,
            window_size: (window.width, window.height),
            focused_widget,
            main_widget,
            active_buffer_id: window.active_buffer_id,
            pending_keys,
            focusable_modes,
        }
    }

    pub(crate) fn mode_for(&self, focus_id: FocusId) -> Option<ModeId> {
        self.focusable_modes.get(&focus_id).map(ModeStack::current)
    }

    pub(crate) fn insert_mode(&mut self, focus_id: FocusId, mode: ModeId) {
        self.focusable_modes.insert(focus_id, ModeStack::new(mode));
        self.sync_active_modes(focus_id, mode);
    }

    pub(crate) fn remove_mode(&mut self, focus_id: FocusId) {
        self.focusable_modes.remove(&focus_id);
    }

    pub(crate) fn push_mode(&mut self, focus_id: FocusId, mode: ModeId) -> bool {
        let current = {
            let Some(stack) = self.focusable_modes.get_mut(&focus_id) else {
                return false;
            };
            stack.push(mode);
            stack.current()
        };
        self.sync_active_modes(focus_id, current);
        true
    }

    pub(crate) fn set_mode(&mut self, focus_id: FocusId, mode: ModeId) -> bool {
        let current = {
            let Some(stack) = self.focusable_modes.get_mut(&focus_id) else {
                return false;
            };
            stack.set(mode);
            stack.current()
        };
        self.sync_active_modes(focus_id, current);
        true
    }

    pub(crate) fn pop_mode(&mut self, focus_id: FocusId) -> Option<Option<ModeId>> {
        let (popped, current) = {
            let stack = self.focusable_modes.get_mut(&focus_id)?;
            let popped = stack.pop();
            (popped, stack.current())
        };
        self.sync_active_modes(focus_id, current);
        Some(popped)
    }

    fn sync_active_modes(&mut self, focus_id: FocusId, mode: ModeId) {
        if self.focused_widget.id == focus_id {
            self.focused_widget.mode = mode;
        }
        if self.main_widget.id == focus_id {
            self.main_widget.mode = mode;
        }
    }
}
