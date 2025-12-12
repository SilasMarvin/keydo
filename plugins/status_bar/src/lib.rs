use keydo_core::buffer::{BufferId, ChangedActiveBuffer};
use keydo_core::plugin::context::PluginContext;
use keydo_core::plugin::{Plugin, PluginRegistrar, PluginResult};
use keydo_core::tui::widget::{DockPosition, KeydoWidget, WidgetContext};
use keydo_core::window::{WindowId, WindowOpened};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::widgets::Paragraph;
use ratatui::widgets::Widget;

/// The UI widget that renders the status bar.
#[derive(Default)]
struct StatusBarWidget {
    active_buffer_name: Option<String>,
}

impl StatusBarWidget {
    fn update_active_buffer_name(
        &mut self,
        buffer_id: &BufferId,
        ctx: &mut WidgetContext,
    ) -> PluginResult {
        tracing::error!("HANDLING ACTIVE BUFFER UPDATE IN WIDGET");
        if let Some(buffer_arc) = ctx.buffers.get(buffer_id) {
            let buffer = buffer_arc.read();
            self.active_buffer_name = Some(buffer.url.to_string());
        }
        Ok(())
    }
}

impl KeydoWidget for StatusBarWidget {
    fn render(&self, area: Rect, buf: &mut Buffer, _ctx: &mut WidgetContext) {
        let Some(text) = &self.active_buffer_name else { return };
        let p = Paragraph::new(text.to_string());
        p.render(area, buf);
    }

    // THOUGHTS:
    // We are going to want other methods here like:
}

pub struct StatusBarPlugin;

impl StatusBarPlugin {
    pub fn new() -> Self {
        Self
    }

    /// Handles the `WindowOpened` event to add the status bar widget to the new window.
    fn on_window_opened(&mut self, window_id: &WindowId, ctx: &mut PluginContext) -> PluginResult {
        tracing::error!("StatusBarPlugin: WindowOpened event for window_id: {}", window_id);

        // THOUGHTS:
        // widget_id could instead be like a WidgetHandle which holds the id and TypeId?
        // We could then verify against the TypeId when we do target.call... when adding event
        // handlers
        let widget = StatusBarWidget::default();
        let widget_id = ctx.window.add_docked_widget(widget, DockPosition::Bottom, 1, 100);

        ctx.window
            .on::<ChangedActiveBuffer>()
            .target::<StatusBarWidget>(widget_id)
            .call(StatusBarWidget::update_active_buffer_name);

        Ok(())
    }
}

impl Plugin for StatusBarPlugin {
    fn setup(&mut self, registrar: &mut PluginRegistrar<Self>) -> PluginResult {
        tracing::error!("SETTING UP STATUS BAR");
        registrar.on::<WindowOpened>().call(Self::on_window_opened);
        Ok(())
    }
}
