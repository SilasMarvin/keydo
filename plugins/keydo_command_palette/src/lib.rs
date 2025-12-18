use keydo_core::action::ActionRegistry;
use keydo_core::action::KeydoAction;
use keydo_core::action::PluginTarget;
use keydo_core::action::WidgetActionIn;
use keydo_core::action::WidgetTarget;
use keydo_core::context::ExecutionContext;
use keydo_core::keymap::LayerId;
use keydo_core::mode::Mode;
use keydo_core::plugin::Plugin;
use keydo_core::plugin::PluginRegistrar;
use keydo_core::plugin::PluginResult;
use keydo_core::plugin::context::PluginExecutionContext;
use keydo_core::term::InputResult;
use keydo_core::term::TerminalInput;
use keydo_core::tui::widget::KeydoWidget;
use keydo_core::tui::widget::WidgetId;
use keydo_core::tui::widget::WidgetInputContext;
use keydo_core::tui::widget::WidgetRenderContext;
use keydo_core::window::WindowOps;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::widgets::Block;
use ratatui::widgets::Borders;
use ratatui::widgets::Paragraph;
use ratatui::widgets::Widget;

const COMMAND_PALETTE_MODE: &str = "keydo_command_palette.palette";

struct CommandPaletteMode;

impl Mode for CommandPaletteMode {
    const ID: &'static str = COMMAND_PALETTE_MODE;
    type Widget = CommandPaletteWidget;
    const TITLE: &'static str = "Command Palette";
    const DESCRIPTION: &'static str = "Modal context for entering commands into the palette.";
}

pub struct OpenCommandPalette;

impl KeydoAction for OpenCommandPalette {
    const ID: &'static str = "keydo_command_palette.open";
    const TITLE: &'static str = "Open Command Palette";
    const DESCRIPTION: &'static str = "Open the command palette widget.";
    const CATEGORY: &'static str = "Command Palette";
    type Params = ();
    type Target = PluginTarget;
}

struct AcceptCommandPalette;

impl KeydoAction for AcceptCommandPalette {
    const ID: &'static str = "keydo_command_palette.accept";
    const TITLE: &'static str = "Accept Command Palette";
    const DESCRIPTION: &'static str = "Execute the current command and close the palette.";
    const CATEGORY: &'static str = "Command Palette";
    type Params = ();
    type Target = WidgetTarget<CommandPaletteWidget>;
}

impl WidgetActionIn<CommandPaletteMode> for AcceptCommandPalette {}

struct CommandPaletteWidget {
    input: String,
    match_info: Option<CommandMatch>,
}

#[derive(Debug, Clone)]
struct CommandMatch {
    id: String,
    title: Option<String>,
    description: Option<String>,
    category: Option<String>,
    usage: String,
    args_help: Option<String>,
}

impl Default for CommandPaletteWidget {
    fn default() -> Self {
        Self { input: String::new(), match_info: None }
    }
}

impl CommandPaletteWidget {
    fn accept(
        &mut self,
        widget_id: WidgetId,
        _payload: &(),
        ctx: &mut WidgetInputContext<'_>,
    ) -> anyhow::Result<()> {
        let command_line = self.input.trim();
        if !command_line.is_empty() {
            ctx.dispatch_command_line(command_line.to_string())?;
        }

        ctx.window_ops().remove_widget(widget_id);
        Ok(())
    }

    fn push_char(&mut self, ch: char) {
        self.input.push(ch);
    }

    fn backspace(&mut self) {
        let _ = self.input.pop();
    }

    fn update_match(&mut self, actions: &ActionRegistry) {
        // This info feels like it should be returned from a method on the ActionRegistry

        let query = self.input.trim();
        let mut results = match actions.search_actions(query, 1) {
            Ok(r) => r,
            Err(err) => {
                tracing::error!("action search failed: {err:#}");
                Vec::new()
            }
        };

        let Some(result) = results.pop() else {
            self.match_info = None;
            return;
        };

        self.match_info = Some(CommandMatch {
            id: result.action.id.0.to_string(),
            title: result.action.metadata.title.as_ref().map(|t| t.to_string()),
            description: result.action.metadata.description.as_ref().map(|t| t.to_string()),
            category: result.action.metadata.category.as_ref().map(|t| t.to_string()),
            usage: result.action.args_help.usage.to_string(),
            args_help: result.action.args_help.full.as_ref().map(|h| h.to_string()),
        });
    }
}

impl KeydoWidget for CommandPaletteWidget {
    fn render(&mut self, area: Rect, buf: &mut Buffer, _ctx: &mut WidgetRenderContext) {
        let block = Block::default().borders(Borders::ALL).title("Command Palette");
        let inner = block.inner(area);
        block.render(area, buf);

        let mut lines = vec![format!(":{}", self.input)];

        if let Some(info) = &self.match_info {
            lines.push(format!("Action: {}", info.id));
            if let Some(title) = &info.title {
                lines.push(format!("Title: {title}"));
            }
            if let Some(category) = &info.category {
                lines.push(format!("Category: {category}"));
            }
            lines.push(format!("Usage: {}", info.usage));
            if let Some(help) = &info.args_help {
                lines.push("Args:".to_string());
                lines.extend(help.lines().map(|l| l.to_string()));
            }
            if let Some(desc) = &info.description {
                lines.push(format!("Desc: {desc}"));
            }
        } else {
            lines.push("No matching action".to_string());
        }

        Paragraph::new(lines.join("\n")).render(inner, buf);
    }

    fn is_focusable(&self) -> bool {
        true
    }

    fn handle_input(&mut self, input: &TerminalInput, ctx: &mut WidgetInputContext) -> InputResult {
        let TerminalInput::Key(key) = input else {
            return InputResult::NotHandled;
        };

        if !key.modifiers.is_empty() {
            return InputResult::NotHandled;
        }

        match key.code {
            crossterm::event::KeyCode::Char(ch) => {
                self.push_char(ch);
                self.update_match(ctx.action_registry());
                InputResult::Handled
            }
            crossterm::event::KeyCode::Backspace => {
                self.backspace();
                self.update_match(ctx.action_registry());
                InputResult::Handled
            }
            _ => InputResult::NotHandled,
        }
    }

    // TODO: Add cursor method
}

pub struct CommandPalettePlugin;

impl CommandPalettePlugin {
    pub fn new() -> Self {
        Self
    }

    fn open(&mut self, _payload: &(), ctx: &mut PluginExecutionContext) -> PluginResult {
        let widget = ctx.window_ops().add_floating_widget(
            CommandPaletteWidget::default(),
            50,
            Box::new(|area| {
                let width = area.width.saturating_mul(3) / 4;
                let height = 14;
                let x = area.x + (area.width.saturating_sub(width)) / 2;
                let y = area.y + (area.height.saturating_sub(height)) / 2;
                Rect { x, y, width, height }
            }),
        );

        ctx.window_ops().set_focus::<CommandPaletteMode>(widget)?;

        tracing::error!("opened command palette widget {}", widget.id());
        Ok(())
    }
}

impl Plugin for CommandPalettePlugin {
    fn setup(&mut self, registrar: &mut PluginRegistrar<'_, Self>) -> PluginResult {
        registrar.action::<OpenCommandPalette>().call(Self::open)?;

        registrar
            .widget_action::<AcceptCommandPalette>()
            .in_mode::<CommandPaletteMode>()
            .call(CommandPaletteWidget::accept)?;

        let layer =
            registrar.keymaps_mut().push_layer(LayerId::new("keydo_command_palette.defaults"), 10);
        layer.bind::<CommandPaletteMode>().action::<AcceptCommandPalette>().keys("Enter");

        Ok(())
    }
}
