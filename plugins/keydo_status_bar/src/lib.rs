use keydo_core::buffer::BufferId;
use keydo_core::buffer::ChangedActiveBuffer;
use keydo_core::context::ExecutionContext;
use keydo_core::plugin::Plugin;
use keydo_core::plugin::PluginRegistrar;
use keydo_core::plugin::PluginResult;
use keydo_core::plugin::context::PluginExecutionContext;
use keydo_core::plugin::deps::ratatui::buffer::Buffer;
use keydo_core::plugin::deps::ratatui::layout::Rect;
use keydo_core::plugin::deps::ratatui::widgets::Paragraph;
use keydo_core::plugin::deps::ratatui::widgets::Widget;
use keydo_core::tui::widget::DockPosition;
use keydo_core::tui::widget::InputContext;
use keydo_core::tui::widget::RenderContext;
use keydo_core::tui::widget::Renderable;
use keydo_core::window::WindowId;
use keydo_core::window::WindowOpened;
use keydo_core::window::WindowOps;

/// The UI widget that renders the status bar.
#[derive(Default)]
struct StatusBarWidget {
    active_buffer_name: Option<String>,
}

impl StatusBarWidget {
    fn update_active_buffer_name(
        &mut self,
        buffer_id: &BufferId,
        ctx: &mut InputContext,
    ) -> PluginResult {
        if let Some(buffer_arc) = ctx.buffers().get(buffer_id) {
            let buffer = buffer_arc.read();
            if let Ok(path) = buffer.url.to_file_path() {
                let root = ctx.workspace().active_root();
                let display_path = path.strip_prefix(root).unwrap_or(&path);
                self.active_buffer_name = Some(display_path.display().to_string());
            } else {
                self.active_buffer_name = Some(buffer.url.to_string());
            }
        }
        Ok(())
    }
}

impl Renderable for StatusBarWidget {
    fn render(&mut self, area: Rect, buf: &mut Buffer, _ctx: &RenderContext) {
        // TODO: Make this look way nicer lol
        let mode = _ctx.snapshot().focused_widget.mode;
        let status_line_text = match &self.active_buffer_name {
            Some(name) => format!("{} | {name}", mode.title()),
            None => mode.title().to_string(),
        };
        let p = Paragraph::new(status_line_text);
        p.render(area, buf);
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
}

pub struct StatusBarPlugin;

impl StatusBarPlugin {
    pub fn new() -> Self {
        Self
    }

    fn on_window_opened(
        &mut self,
        _window_id: &WindowId,
        ctx: &mut PluginExecutionContext,
    ) -> PluginResult {
        let widget = StatusBarWidget::default();
        let widget_handle =
            ctx.window_ops().add_docked_render(widget, DockPosition::Bottom, 1, 100);

        ctx.window_ops()
            .on::<ChangedActiveBuffer>()
            .target_render(widget_handle)
            .call(StatusBarWidget::update_active_buffer_name);

        Ok(())
    }
}

impl Plugin for StatusBarPlugin {
    fn setup(&mut self, registrar: &mut PluginRegistrar<'_, Self>) -> PluginResult {
        registrar.on::<WindowOpened>().call(Self::on_window_opened);
        Ok(())
    }
}
