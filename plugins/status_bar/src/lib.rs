use keydo_core::buffer::BufferId;
use keydo_core::buffer::ChangedActiveBuffer;
use keydo_core::context::ExecutionContext;
use keydo_core::plugin::Plugin;
use keydo_core::plugin::PluginRegistrar;
use keydo_core::plugin::PluginResult;
use keydo_core::plugin::context::PluginExecutionContext;
use keydo_core::tui::widget::DockPosition;
use keydo_core::tui::widget::KeydoWidget;
use keydo_core::tui::widget::WidgetInputContext;
use keydo_core::tui::widget::WidgetRenderContext;
use keydo_core::window::WindowId;
use keydo_core::window::WindowOpened;
use keydo_core::window::WindowOps;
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
        ctx: &mut WidgetInputContext,
    ) -> PluginResult {
        tracing::error!("HANDLING ACTIVE BUFFER UPDATE IN WIDGET");
        if let Some(buffer_arc) = ctx.buffers_mut().get(buffer_id) {
            let buffer = buffer_arc.read();
            self.active_buffer_name = Some(buffer.url.to_string());
        }
        Ok(())
    }
}

impl KeydoWidget for StatusBarWidget {
    fn render(&mut self, area: Rect, buf: &mut Buffer, _ctx: &mut WidgetRenderContext) {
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
    fn on_window_opened(
        &mut self,
        window_id: &WindowId,
        ctx: &mut PluginExecutionContext,
    ) -> PluginResult {
        tracing::error!("StatusBarPlugin: WindowOpened event for window_id: {}", window_id);

        let widget = StatusBarWidget::default();
        let widget_handle =
            ctx.window_ops().add_docked_widget(widget, DockPosition::Bottom, 1, 100);

        ctx.window_ops()
            .on::<ChangedActiveBuffer>()
            .target(widget_handle)
            .call(StatusBarWidget::update_active_buffer_name);

        Ok(())
    }
}

impl Plugin for StatusBarPlugin {
    fn setup(&mut self, registrar: &mut PluginRegistrar<'_, Self>) -> PluginResult {
        tracing::error!("SETTING UP STATUS BAR");
        registrar.on::<WindowOpened>().call(Self::on_window_opened);
        Ok(())
    }
}
