use keydo_core::action::KeydoAction;
use keydo_core::action::PluginTarget;
use keydo_core::action::WidgetActionIn;
use keydo_core::action::WidgetTarget;
use keydo_core::keymap::LayerId;
use keydo_core::mode::Mode;
use keydo_core::plugin::Plugin;
use keydo_core::plugin::PluginRegistrar;
use keydo_core::plugin::PluginResult;
use keydo_core::plugin::context::PluginContext;
use keydo_core::term::InputResult;
use keydo_core::term::TerminalInput;
use keydo_core::tui::widget::KeydoWidget;
use keydo_core::tui::widget::WidgetEventContext;
use keydo_core::tui::widget::WidgetId;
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
    const TITLE: Option<&'static str> = Some("Command Palette");
}

pub struct OpenCommandPalette;

impl KeydoAction for OpenCommandPalette {
    const ID: &'static str = "keydo_command_palette.open";
    const TITLE: Option<&'static str> = Some("Open Command Palette");
    type Payload = ();
    type Target = PluginTarget;
}

struct AcceptCommandPalette;

impl KeydoAction for AcceptCommandPalette {
    const ID: &'static str = "keydo_command_palette.accept";
    const TITLE: Option<&'static str> = Some("Accept Command Palette");
    type Payload = ();
    type Target = WidgetTarget<CommandPaletteWidget>;
}

impl WidgetActionIn<CommandPaletteMode> for AcceptCommandPalette {}

struct CommandPaletteWidget {
    input: String,
}

impl Default for CommandPaletteWidget {
    fn default() -> Self {
        Self { input: String::new() }
    }
}

impl CommandPaletteWidget {
    fn accept(
        &mut self,
        widget_id: WidgetId,
        _payload: &(),
        ctx: &mut WidgetEventContext<'_>,
    ) -> anyhow::Result<()> {
        let command_line = self.input.trim();
        if !command_line.is_empty() {
            ctx.invoke_command_line(command_line.to_string());
        }

        ctx.window().remove_widget(widget_id);
        Ok(())
    }

    fn push_char(&mut self, ch: char) {
        self.input.push(ch);
    }

    fn backspace(&mut self) {
        let _ = self.input.pop();
    }
}

impl KeydoWidget for CommandPaletteWidget {
    fn render(&self, area: Rect, buf: &mut Buffer, _ctx: &mut WidgetRenderContext) {
        let block = Block::default().borders(Borders::ALL).title("Command Palette");
        let inner = block.inner(area);
        block.render(area, buf);

        let text = format!(":{}", self.input);
        Paragraph::new(text).render(inner, buf);
    }

    fn is_focusable(&self) -> bool {
        true
    }

    fn handle_input(
        &mut self,
        input: &TerminalInput,
        _ctx: &mut WidgetEventContext,
    ) -> InputResult {
        let TerminalInput::Key(key) = input else {
            return InputResult::NotHandled;
        };

        if !key.modifiers.is_empty() {
            return InputResult::NotHandled;
        }

        match key.code {
            crossterm::event::KeyCode::Char(ch) => {
                self.push_char(ch);
                InputResult::Handled
            }
            crossterm::event::KeyCode::Backspace => {
                self.backspace();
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

    fn open(&mut self, _payload: &(), ctx: &mut PluginContext) -> PluginResult {
        let widget_id = ctx.window().add_floating_widget(
            CommandPaletteWidget::default(),
            50,
            Box::new(|area| {
                let width = area.width.saturating_mul(3) / 4;
                let height = 3;
                let x = area.x + (area.width.saturating_sub(width)) / 2;
                let y = area.y + (area.height.saturating_sub(height)) / 2;
                Rect { x, y, width, height }
            }),
        );

        ctx.window().set_focus::<CommandPaletteMode>(widget_id);

        tracing::error!("opened command palette widget {widget_id}");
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
