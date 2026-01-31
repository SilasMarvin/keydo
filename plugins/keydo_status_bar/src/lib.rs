use keydo_core::buffer::BufferId;
use keydo_core::buffer::events::FocusedBuffer;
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
use tracing::error;
use unicode_width::UnicodeWidthStr;

/// The UI widget that renders the status bar.
#[derive(Default)]
struct StatusBarWidget {
    active_buffer_name: Option<String>,
    server_id: Option<u64>,
    window_id: Option<WindowId>,
}

impl StatusBarWidget {
    fn with_context(server_id: u64, window_id: WindowId) -> Self {
        Self { active_buffer_name: None, server_id: Some(server_id), window_id: Some(window_id) }
    }

    fn update_active_buffer_name(
        &mut self,
        buffer_id: &BufferId,
        ctx: &mut InputContext,
    ) -> PluginResult {
        if let Some(buffer_arc) = ctx.buffers().get(*buffer_id) {
            let buffer = buffer_arc.read();
            match &buffer.source {
                keydo_core::buffer::core::BufferSource::File { path, .. } => {
                    let root = ctx.workspace().active_root();
                    let display_path = path.strip_prefix(root).unwrap_or(path);
                    self.active_buffer_name = Some(display_path.display().to_string());
                    error!(
                        buffer_id = %buffer_id,
                        file_path = %path.display(),
                        display_path = %display_path.display(),
                        "Status bar set active buffer name from file"
                    );
                }
                keydo_core::buffer::core::BufferSource::Memory { name } => {
                    self.active_buffer_name = Some(name.clone());
                    error!(
                        buffer_id = %buffer_id,
                        name = %name,
                        "Status bar set active buffer name from memory"
                    );
                }
            }
        } else {
            error!(
                buffer_id = %buffer_id,
                "Status bar failed to set active buffer name: buffer not found"
            );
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
        let left = Paragraph::new(status_line_text);
        left.render(area, buf);

        if let Some(server_id) = self.server_id {
            let right_text = match self.window_id {
                Some(window_id) => format!("srv:{server_id} win:{window_id}"),
                None => format!("srv:{server_id}"),
            };
            let right_width = UnicodeWidthStr::width(right_text.as_str()) as u16;
            if right_width > 0 && right_width <= area.width {
                let right_area = Rect {
                    x: area.x + area.width.saturating_sub(right_width),
                    y: area.y,
                    width: right_width,
                    height: area.height,
                };
                let right = Paragraph::new(right_text);
                right.render(right_area, buf);
            }
        }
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
        window_id: &WindowId,
        ctx: &mut PluginExecutionContext,
    ) -> PluginResult {
        let widget = StatusBarWidget::with_context(ctx.server_id(), *window_id);
        let widget_handle =
            ctx.window_ops().add_docked_render(widget, DockPosition::Bottom, 1, 100);

        ctx.window_ops()
            .on::<FocusedBuffer>()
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
