use std::sync::Arc;

use keydo::plugin::context::PluginContext;
use keydo::plugin::{Plugin, PluginRegistrar, PluginResult};
use keydo_core::buffer::{BufferId, ChangedActiveBuffer};
use keydo_core::tui::widget::{DockPosition, DockedWidget, KeydoWidget, WidgetContext};
use keydo_core::window::{WindowId, WindowOpened};
use parking_lot::RwLock;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::widgets::Paragraph;
use ratatui::widgets::Widget;

/// The shared state for the status bar.
#[derive(Default)]
struct StatusBarState {
    active_buffer_name: String,
}

/// The UI widget that renders the status bar.
struct StatusBarWidget {
    state: Arc<RwLock<StatusBarState>>,
}

impl KeydoWidget for StatusBarWidget {
    fn render(&self, area: Rect, buf: &mut Buffer, _ctx: &WidgetContext) {
        let state = self.state.read();
        let text = if state.active_buffer_name.is_empty() {
            "No active buffer".to_string()
        } else {
            format!("Active Buffer: {}", state.active_buffer_name)
        };

        let p = Paragraph::new(text);
        p.render(area, buf);
    }
}

pub struct StatusBarPlugin {
    state: Arc<RwLock<StatusBarState>>,
}

impl StatusBarPlugin {
    pub fn new() -> Self {
        Self { state: Arc::new(RwLock::new(StatusBarState::default())) }
    }

    /// Handles the `WindowOpened` event to add the status bar widget to the new window.
    fn on_window_opened(&mut self, window_id: &WindowId, ctx: &mut PluginContext) -> PluginResult {
        tracing::info!("StatusBarPlugin: WindowOpened event for window_id: {}", window_id);

        let widget = Box::new(StatusBarWidget { state: Arc::clone(&self.state) });
        let docked_widget = DockedWidget::new(widget, DockPosition::Bottom, 1, 100); // priority 100 to be outer
        ctx.window.add_docked_widget(docked_widget);

        Ok(())
    }

    /// Handles the `ChangedActiveBuffer` event to update the status bar's displayed buffer name.
    fn on_changed_active_buffer(
        &mut self,
        buffer_id: &BufferId,
        ctx: &mut PluginContext,
    ) -> PluginResult {
        self.update_active_buffer_name(buffer_id, ctx);
        Ok(())
    }

    /// Helper to update the internal state with the active buffer's name/URL.
    fn update_active_buffer_name(&self, buffer_id: &BufferId, ctx: &PluginContext) {
        let mut state = self.state.write();
        if let Some(buffer_arc) = ctx.buffers.get(buffer_id) {
            let buffer = buffer_arc.read();
            state.active_buffer_name = buffer.url.to_string();
        } else {
            state.active_buffer_name = format!("Unknown Buffer ({})", buffer_id);
        }
    }
}

impl Plugin for StatusBarPlugin {
    fn setup(&mut self, registrar: &mut PluginRegistrar<Self>) -> PluginResult {
        registrar.on::<WindowOpened>().call(Self::on_window_opened);
        registrar.on::<ChangedActiveBuffer>().call(Self::on_changed_active_buffer);
        Ok(())
    }
}
