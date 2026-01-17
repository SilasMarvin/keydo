use std::collections::HashMap;

use clap::Parser;
use keydo_core::action::ActionRegistry;
use keydo_core::action::ActionRequest;
use keydo_core::action::KeydoAction;
use keydo_core::action::ParsedActionParams;
use keydo_core::action::PluginTarget;
use keydo_core::action::WidgetTarget;
use keydo_core::command::CommandExt;
use keydo_core::command::LaunchMode;
use keydo_core::context::ExecutionContext;
use keydo_core::input::TextInputConfig;
use keydo_core::input::TextInputMapper;
use keydo_core::keymap::LayerId;
use keydo_core::mode::Mode;
use keydo_core::mode::ModeId;
use keydo_core::notification::Notification;
use keydo_core::plugin::Plugin;
use keydo_core::plugin::PluginRegistrar;
use keydo_core::plugin::PluginResult;
use keydo_core::plugin::context::PluginExecutionContext;
use keydo_core::register_action;
use keydo_core::register_widget_action_in;
use keydo_core::term::InputResult;
use keydo_core::term::TerminalInput;
use keydo_core::tui::widget::Focusable;
use keydo_core::tui::widget::InputContext;
use keydo_core::tui::widget::RenderContext;
use keydo_core::tui::widget::Renderable;
use keydo_core::tui::widget::WidgetId;
use keydo_core::tui::widget::cursor::Cursor;
use keydo_core::tui::widget::input_line::InputLine;
use keydo_core::window::WindowOps;
use ratatui::buffer::Buffer;
use ratatui::layout::Constraint;
use ratatui::layout::Direction;
use ratatui::layout::Layout;
use ratatui::layout::Rect;
use ratatui::prelude::Stylize;
use ratatui::prelude::Widget;
use ratatui::style::Style;
use ratatui::widgets::Block;
use ratatui::widgets::Borders;
use ratatui::widgets::List;
use ratatui::widgets::ListItem;
use ratatui::widgets::ListState;
use ratatui::widgets::Paragraph;
use ratatui::widgets::StatefulWidget;
use serde::Deserialize;
use serde::Serialize;

const COMMAND_PALETTE_MODE: &str = "keydo_command_palette.palette";

struct CommandPaletteMode;

impl Mode for CommandPaletteMode {
    const ID: &'static str = COMMAND_PALETTE_MODE;
    const TITLE: &'static str = "Command Palette";
    const DESCRIPTION: &'static str = "Modal context for entering commands into the palette.";
    type Widget = CommandPaletteWidget;
}

register_action!(OpenCommandPalette, CommandPalettePlugin::open);
register_action!(ShowCommandPalette, CommandPalettePlugin::show);

pub struct OpenCommandPalette;

impl KeydoAction for OpenCommandPalette {
    const ID: &'static str = "keydo_command_palette.open";
    const TITLE: &'static str = "Open Command Palette";
    const DESCRIPTION: &'static str = "Open the command palette widget.";
    const CATEGORY: &'static str = "Command Palette";
    type Params = ();
    type Target = PluginTarget<CommandPalettePlugin>;
}

pub struct ShowCommandPalette;

#[derive(Debug, Parser, Serialize, Deserialize)]
pub struct ShowCommandPaletteArgs {
    #[arg(long)]
    pub parent_window: u64,
}

impl KeydoAction for ShowCommandPalette {
    const ID: &'static str = "keydo_command_palette.show";
    const TITLE: &'static str = "Show Command Palette";
    const DESCRIPTION: &'static str = "Show the command palette widget in the current window.";
    const CATEGORY: &'static str = "Command Palette";
    type Params = ParsedActionParams<ShowCommandPaletteArgs>;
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

struct NextCommandPaletteMatch;

impl KeydoAction for NextCommandPaletteMatch {
    const ID: &'static str = "keydo_command_palette.next_match";
    const TITLE: &'static str = "Next Command Palette Match";
    const DESCRIPTION: &'static str = "Move selection to the next command palette match.";
    const CATEGORY: &'static str = "Command Palette";
    type Params = ();
    type Target = WidgetTarget<CommandPaletteWidget>;
}

register_widget_action_in!(
    NextCommandPaletteMatch,
    CommandPaletteMode,
    CommandPaletteWidget::select_next
);

struct PrevCommandPaletteMatch;

impl KeydoAction for PrevCommandPaletteMatch {
    const ID: &'static str = "keydo_command_palette.prev_match";
    const TITLE: &'static str = "Previous Command Palette Match";
    const DESCRIPTION: &'static str = "Move selection to the previous command palette match.";
    const CATEGORY: &'static str = "Command Palette";
    type Params = ();
    type Target = WidgetTarget<CommandPaletteWidget>;
}

register_widget_action_in!(
    PrevCommandPaletteMatch,
    CommandPaletteMode,
    CommandPaletteWidget::select_prev
);

struct CommandPaletteWidget {
    input: InputLine,
    all_actions: Vec<ActionEntry>,
    action_index: HashMap<String, usize>,
    matches: Vec<usize>,
    selected: usize,
}

#[derive(Debug, Clone)]
struct ActionEntry {
    id: String,
    title: Option<String>,
    description: Option<String>,
    category: Option<String>,
    usage: String,
    args_help: Option<String>,
}

impl ActionEntry {
    fn label(&self) -> String {
        let title = self.title.as_deref().unwrap_or(self.id.as_str());
        format!("{title} — {}", self.id)
    }
}

impl CommandPaletteWidget {
    fn new(action_registry: &ActionRegistry) -> Self {
        let mut all_actions = Vec::new();
        let mut action_index = HashMap::new();
        for action in action_registry.actions() {
            let entry = ActionEntry::from_action(action);
            action_index.insert(entry.id.clone(), all_actions.len());
            all_actions.push(entry);
        }

        let mut widget = Self {
            input: InputLine::new().with_prefix("› ").with_mapper(TextInputMapper::new(
                TextInputConfig {
                    allow_tab: false,
                    allow_enter: false, // keep Enter bound to AcceptCommandPalette action
                    ..Default::default()
                },
            )),
            all_actions,
            action_index,
            matches: Vec::new(),
            selected: 0,
        };
        widget.update_matches(action_registry);
        widget
    }
}

impl CommandPaletteWidget {
    fn accept(
        &mut self,
        widget_id: WidgetId,
        _payload: &(),
        ctx: &mut InputContext<'_>,
    ) -> anyhow::Result<()> {
        let Some(action_id) = self.selected_action_id() else {
            ctx.notify(Notification::error("No command to run."));
            return Ok(());
        };

        let command_line = self.command_line_for_action(&action_id);
        match ctx.dispatch_action(ActionRequest::command_line(command_line)) {
            Ok(()) => {
                ctx.window_ops().remove_widget(widget_id);
                Ok(())
            }
            Err(err) => {
                ctx.notify(Notification::error(err.to_string()));
                Ok(())
            }
        }
    }

    fn select_next(
        &mut self,
        _widget_id: WidgetId,
        _payload: &(),
        _ctx: &mut InputContext<'_>,
    ) -> anyhow::Result<()> {
        let max = self.matches.len();
        if max == 0 {
            return Ok(());
        }
        self.selected = (self.selected + 1).min(max.saturating_sub(1));
        Ok(())
    }

    fn select_prev(
        &mut self,
        _widget_id: WidgetId,
        _payload: &(),
        _ctx: &mut InputContext<'_>,
    ) -> anyhow::Result<()> {
        if self.selected > 0 {
            self.selected -= 1;
        }
        Ok(())
    }

    fn selected_action(&self) -> Option<&ActionEntry> {
        let index = *self.matches.get(self.selected)?;
        self.all_actions.get(index)
    }

    fn selected_action_id(&self) -> Option<String> {
        self.selected_action().map(|entry| entry.id.clone())
    }

    fn command_line_for_action(&self, action_id: &str) -> String {
        let raw = self.input.text();
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return action_id.to_string();
        }

        let mut splitter = trimmed.splitn(2, char::is_whitespace);
        let _first = splitter.next().unwrap_or("");
        let rest = splitter.next().unwrap_or("").trim_start();
        if rest.is_empty() { action_id.to_string() } else { format!("{action_id} {rest}") }
    }

    fn top_match_id(&self) -> Option<&str> {
        let index = *self.matches.first()?;
        self.all_actions.get(index).map(|entry| entry.id.as_str())
    }

    fn apply_tab_completion(&mut self) -> bool {
        let Some(action_id) = self.top_match_id() else {
            return false;
        };

        let raw = self.input.text();
        let trimmed = raw.trim_start();
        if trimmed.is_empty() {
            self.input.set_text(format!("{action_id} "));
            return true;
        }

        let mut splitter = trimmed.splitn(2, char::is_whitespace);
        let _first = splitter.next().unwrap_or("");
        let rest = splitter.next().unwrap_or("").trim_start();
        if rest.is_empty() {
            self.input.set_text(format!("{action_id} "));
        } else {
            self.input.set_text(format!("{action_id} {rest}"));
        }
        true
    }

    fn update_matches(&mut self, actions: &ActionRegistry) {
        let query = self.action_query();
        if query.is_empty() {
            self.matches = (0..self.all_actions.len()).collect();
        } else {
            let results = match actions.search_actions(&query, self.all_actions.len().max(1)) {
                Ok(r) => r,
                Err(err) => {
                    tracing::error!("action search failed: {err:#}");
                    Vec::new()
                }
            };
            self.matches = results
                .into_iter()
                .filter_map(|result| self.action_index.get(result.action.id.0).copied())
                .collect();
        }

        if self.selected >= self.matches.len() {
            self.selected = 0;
        }
    }

    fn action_query(&self) -> String {
        let raw = self.input.text();
        let trimmed = raw.trim_start();
        trimmed.split_whitespace().next().unwrap_or("").to_string()
    }
}

impl ActionEntry {
    fn from_action(action: &keydo_core::action::RegisteredAction) -> Self {
        ActionEntry {
            id: action.id.0.to_string(),
            title: action.metadata.title.as_ref().map(|t| t.to_string()),
            description: action.metadata.description.as_ref().map(|t| t.to_string()),
            category: action.metadata.category.as_ref().map(|t| t.to_string()),
            usage: action.args_help.usage.to_string(),
            args_help: action.args_help.full.as_ref().map(|h| h.to_string()),
        }
    }
}

impl Renderable for CommandPaletteWidget {
    fn render(&mut self, area: Rect, buf: &mut Buffer, ctx: &RenderContext) {
        let outer = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([Constraint::Percentage(55), Constraint::Percentage(45)])
            .split(area);
        let left = outer[0];
        let right = outer[1];

        let left_layout = Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Length(1), Constraint::Min(1)])
            .split(left);
        self.input.render(left_layout[0], buf, ctx);
        let input_style = ctx.runtime().theme().get("ui.text.focus");
        buf.set_style(left_layout[0], input_style);

        let list_block = Block::default().borders(Borders::ALL).title("Commands");
        let list_area = list_block.inner(left_layout[1]);
        list_block.render(left_layout[1], buf);

        let items: Vec<ListItem> = self
            .matches
            .iter()
            .filter_map(|index| self.all_actions.get(*index))
            .map(|entry| ListItem::new(entry.label()))
            .collect();

        let mut state = ListState::default();
        if !items.is_empty() {
            let selected = self.selected.min(items.len().saturating_sub(1));
            state.select(Some(selected));
        }
        let list = List::new(items).highlight_style(Style::default().reversed());
        StatefulWidget::render(list, list_area, buf, &mut state);

        let mut lines: Vec<String> = Vec::new();
        if let Some(info) = self.selected_action() {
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
        } else if self.all_actions.is_empty() {
            lines.push("No actions registered.".to_string());
        } else {
            lines.push("No matching action.".to_string());
        }

        let info_block = Block::default().borders(Borders::ALL).title("Details");
        let info_area = info_block.inner(right);
        info_block.render(right, buf);
        if !lines.is_empty() {
            Paragraph::new(lines.join("\n")).render(info_area, buf);
        }
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
}

impl Focusable for CommandPaletteWidget {
    fn cursor(&self, area: Rect, ctx: &RenderContext) -> Option<Cursor> {
        let layout = Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Length(1), Constraint::Min(1)])
            .split(area);
        self.input.cursor(layout[0], ctx)
    }

    fn handle_input(&mut self, input: &TerminalInput, ctx: &mut InputContext) -> InputResult {
        if let TerminalInput::Key(key) = input {
            if matches!(
                key.code,
                crossterm::event::KeyCode::Tab | crossterm::event::KeyCode::BackTab
            ) {
                if self.apply_tab_completion() {
                    self.update_matches(ctx.action_registry());
                    self.selected = 0;
                    return InputResult::Handled;
                }
            }
        }

        let res = self.input.handle_input(input, ctx);
        if res == InputResult::Handled {
            self.update_matches(ctx.action_registry());
            self.selected = 0;
        }
        res
    }
}

pub struct CommandPalettePlugin;

impl CommandPalettePlugin {
    pub fn new() -> Self {
        Self
    }

    fn open(&mut self, _payload: &(), ctx: &mut PluginExecutionContext) -> PluginResult {
        let mut command = std::process::Command::new("kdc");
        command.arg("run");
        command.arg("--server");
        command.arg(ctx.server_id().to_string());
        command.arg("--action");
        command
            .arg(format!("keydo_command_palette.show --parent-window {}", ctx.window().window_id));
        command.run_in_pane(ctx, LaunchMode::Float)?;
        Ok(())
    }

    fn show(
        &mut self,
        payload: &ParsedActionParams<ShowCommandPaletteArgs>,
        ctx: &mut PluginExecutionContext,
    ) -> PluginResult {
        tracing::error!("RUNNING SHOW");
        let _parent_window_id = payload.params.parent_window;
        let widget = CommandPaletteWidget::new(ctx.action_registry());
        let widget_handle = ctx.window_ops().set_main_focus::<CommandPaletteMode>(widget);
        ctx.window_ops().set_focus::<CommandPaletteMode>(widget_handle)?;
        ctx.dispatch_bus().request_exit_on_mode_change_from(ModeId::new(COMMAND_PALETTE_MODE));
        Ok(())
    }
}

impl Plugin for CommandPalettePlugin {
    fn setup(&mut self, registrar: &mut PluginRegistrar<'_, Self>) -> PluginResult {
        let layer =
            registrar.keymaps_mut().push_layer(LayerId::new("keydo_command_palette.defaults"), 10);
        layer.bind::<CommandPaletteMode>().action::<AcceptCommandPalette>().keys("Enter");
        layer.bind::<CommandPaletteMode>().action::<NextCommandPaletteMatch>().keys("Down");
        layer.bind::<CommandPaletteMode>().action::<PrevCommandPaletteMatch>().keys("Up");

        Ok(())
    }
}
