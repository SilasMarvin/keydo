use keydo_core::action::ActionRegistry;
use keydo_core::action::KeydoAction;
use keydo_core::action::PluginTarget;
use keydo_core::action::WidgetTarget;
use keydo_core::context::ExecutionContext;
use keydo_core::input::TextInputConfig;
use keydo_core::input::TextInputMapper;
use keydo_core::keymap::LayerId;
use keydo_core::mode::Mode;
use keydo_core::plugin::Plugin;
use keydo_core::plugin::PluginRegistrar;
use keydo_core::plugin::PluginResult;
use keydo_core::plugin::context::PluginExecutionContext;
use keydo_core::register_action;
use keydo_core::register_widget_action_in;
use keydo_core::term::InputResult;
use keydo_core::term::TerminalInput;
use keydo_core::tui::widget::FocusRenderContext;
use keydo_core::tui::widget::FocusWidget;
use keydo_core::tui::widget::InputContext;
use keydo_core::tui::widget::WidgetId;
use keydo_core::tui::widget::cursor::Cursor;
use keydo_core::tui::widget::input_line::InputLine;
use keydo_core::window::WindowOps;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::widgets::Block;
use ratatui::widgets::Borders;
use ratatui::widgets::Paragraph;
use ratatui::widgets::Widget;

const COMMAND_PALETTE_MODE: &str = "keydo_command_palette.palette";

// How the current widget system works:
// 1. define modes that operate on some type Widget
// 2. Define actions -- actions can operate on:
// - 1. plugins
// - 2. specific widgets
// 3. for actions that operate on specific widgets, specify modes that action is availble in
//
// This system allows for multiple modes that operate on a widget.
// Multiple actions that operate on a widget.
// Actions to be easily added to and removed from modes.

struct CommandPaletteMode;

impl Mode for CommandPaletteMode {
    const ID: &'static str = COMMAND_PALETTE_MODE;
    const TITLE: &'static str = "Command Palette";
    const DESCRIPTION: &'static str = "Modal context for entering commands into the palette.";
    type Widget = CommandPaletteWidget;
}

register_action!(OpenCommandPalette, CommandPalettePlugin::open);

pub struct OpenCommandPalette;

impl KeydoAction for OpenCommandPalette {
    const ID: &'static str = "keydo_command_palette.open";
    const TITLE: &'static str = "Open Command Palette";
    const DESCRIPTION: &'static str = "Open the command palette widget.";
    const CATEGORY: &'static str = "Command Palette";
    type Params = ();
    type Target = PluginTarget<CommandPalettePlugin>;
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

register_widget_action_in!(AcceptCommandPalette, CommandPaletteMode, CommandPaletteWidget::accept);

struct CommandPaletteWidget {
    container: Block<'static>,
    input: InputLine,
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
        Self {
            container: Block::default().borders(Borders::ALL).title("Command Palette"),
            input: InputLine::new().with_prefix(":").with_mapper(TextInputMapper::new(
                TextInputConfig {
                    allow_tab: false,
                    allow_enter: false, // keep Enter bound to AcceptCommandPalette action
                    ..Default::default()
                },
            )),
            match_info: None,
        }
    }
}

impl CommandPaletteWidget {
    fn accept(
        &mut self,
        widget_id: WidgetId,
        _payload: &(),
        ctx: &mut InputContext<'_>,
    ) -> anyhow::Result<()> {
        let command_line = self.input.text();
        let command_line = command_line.trim();
        if !command_line.is_empty() {
            ctx.dispatch_command_line(command_line.to_string())?;
        }

        ctx.window_ops().remove_widget(widget_id);
        Ok(())
    }

    fn update_match(&mut self, actions: &ActionRegistry) {
        let query = self.input.text();
        let query = query.trim();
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

        // TODO: We don't need our own CommandMatch struct anymore I think? -- confirm this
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

impl FocusWidget for CommandPaletteWidget {
    fn render(&mut self, area: Rect, buf: &mut Buffer, ctx: &FocusRenderContext) {
        let inner = self.container.inner(area);
        self.container.clone().render(area, buf);

        // Render input line at the top of the inner area
        if inner.height > 0 {
            let input_area = Rect { x: inner.x, y: inner.y, width: inner.width, height: 1 };
            self.input.render(input_area, buf, ctx);
        }

        let mut lines: Vec<String> = Vec::new();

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

        if !lines.is_empty() && inner.height > 1 {
            let info_area = Rect {
                x: inner.x,
                y: inner.y + 1,
                width: inner.width,
                height: inner.height.saturating_sub(1),
            };
            Paragraph::new(lines.join("\n")).render(info_area, buf);
        }
    }

    fn cursor(&self, area: Rect, ctx: &FocusRenderContext) -> Option<Cursor> {
        let inner = self.container.inner(area);
        self.input.cursor(inner, ctx)
    }

    fn handle_input(&mut self, input: &TerminalInput, ctx: &mut InputContext) -> InputResult {
        let res = self.input.handle_input(input, ctx);
        if res == InputResult::Handled {
            self.update_match(ctx.action_registry());
        }
        res
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
}

pub struct CommandPalettePlugin;

impl CommandPalettePlugin {
    pub fn new() -> Self {
        Self
    }

    fn open(&mut self, _payload: &(), ctx: &mut PluginExecutionContext) -> PluginResult {
        let widget = ctx.window_ops().add_floating_focus::<CommandPaletteMode>(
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
        let layer =
            registrar.keymaps_mut().push_layer(LayerId::new("keydo_command_palette.defaults"), 10);
        layer.bind::<CommandPaletteMode>().action::<AcceptCommandPalette>().keys("Enter");

        Ok(())
    }
}
