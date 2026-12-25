use std::any::TypeId;
use std::collections::HashMap;

use keydo_core::Tendril;
use keydo_core::action::Action;
use keydo_core::action::ActionId;
use keydo_core::action::PluginTarget;
use keydo_core::action::WidgetActionOutcome;
use keydo_core::action::WidgetTarget;
use keydo_core::action::registry::ActionKind;
use keydo_core::action::registry::ActionRegistry;
use keydo_core::action::request::ActionRequest;
use keydo_core::command::CommandExt;
use keydo_core::context::Ctx;
use keydo_core::context::CtxMut;
use keydo_core::context::InWindow;
use keydo_core::context::Of;
use keydo_core::input::TextInputConfig;
use keydo_core::input::TextInputMapper;
use keydo_core::keymap::BindingInvocation;
use keydo_core::keymap::KeymapRegistry;
use keydo_core::mode::Mode;
use keydo_core::multiplexer::LaunchMode;
use keydo_core::notification::Notification;
use keydo_core::notification::UserNotification;
use keydo_core::plugin::Plugin;
use keydo_core::plugin::deps::ratatui::buffer::Buffer;
use keydo_core::plugin::deps::ratatui::layout::Constraint;
use keydo_core::plugin::deps::ratatui::layout::Direction;
use keydo_core::plugin::deps::ratatui::layout::Layout;
use keydo_core::plugin::deps::ratatui::layout::Rect;
use keydo_core::plugin::deps::ratatui::prelude::Widget;
use keydo_core::plugin::deps::ratatui::style::Style;
use keydo_core::plugin::deps::ratatui::text::Line;
use keydo_core::plugin::deps::ratatui::text::Span;
use keydo_core::plugin::deps::ratatui::widgets::Block;
use keydo_core::plugin::deps::ratatui::widgets::Borders;
use keydo_core::plugin::deps::ratatui::widgets::Cell;
use keydo_core::plugin::deps::ratatui::widgets::Paragraph;
use keydo_core::plugin::deps::ratatui::widgets::Row;
use keydo_core::plugin::deps::ratatui::widgets::StatefulWidget;
use keydo_core::plugin::deps::ratatui::widgets::Table;
use keydo_core::plugin::deps::ratatui::widgets::TableState;
use keydo_core::plugin::registrar::PluginRegistrar;
use keydo_core::register_action;
use keydo_core::register_mode;
use keydo_core::term::TerminalInput;
use keydo_core::theme::ui;
use keydo_core::tui::widget::Focus;
use keydo_core::tui::widget::Focusable;
use keydo_core::tui::widget::Renderable;
use keydo_core::tui::widget::cursor::Cursor;
use keydo_core::tui::widget::input_line::InputLine;
use keydo_core::window::handle::ActiveWidget;
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

const COMMAND_PALETTE_MODE: &str = "keydo_command_palette.palette";

struct CommandPaletteMode;

impl Mode for CommandPaletteMode {
    const ID: &'static str = COMMAND_PALETTE_MODE;
    const TITLE: &'static str = "Command Palette";
    const DESCRIPTION: &'static str = "Modal context for entering commands into the palette.";
    type Widget = CommandPaletteWidget;
}

register_mode!(CommandPaletteMode);

register_action!(OpenCommandPalette, CommandPalettePlugin::open);
register_action!(ShowCommandPalette, CommandPalettePlugin::show);

pub struct OpenCommandPalette;

impl Action for OpenCommandPalette {
    const ID: &'static str = "keydo_command_palette.open_command_palette";
    const TITLE: &'static str = "Open Command Palette";
    const DESCRIPTION: &'static str = "Search for an action and run it.";
    const CATEGORY: &'static str = "Command Palette";
    type Params = ();
    type Target = PluginTarget<CommandPalettePlugin>;
}

pub struct ShowCommandPalette;

impl Action for ShowCommandPalette {
    const ID: &'static str = "keydo_command_palette.show_command_palette";
    const TITLE: &'static str = "Show Command Palette";
    const DESCRIPTION: &'static str = "Show the command palette in the current window.";
    const CATEGORY: &'static str = "Command Palette";
    const SEARCHABLE: bool = false;
    type Params = ();
    type Target = PluginTarget<CommandPalettePlugin>;
}

struct RunSelectedCommand;

impl Action for RunSelectedCommand {
    const ID: &'static str = "keydo_command_palette.run_selected_command";
    const TITLE: &'static str = "Run Selected Command";
    const DESCRIPTION: &'static str = "Run the selected command and close the palette.";
    const CATEGORY: &'static str = "Command Palette";
    const SEARCHABLE: bool = false;
    type Params = ();
    type Target = WidgetTarget<CommandPaletteWidget>;
}

register_action!(RunSelectedCommand, in CommandPaletteMode, CommandPaletteWidget::accept);

struct CancelCommandPalette;

impl Action for CancelCommandPalette {
    const ID: &'static str = "keydo_command_palette.cancel_command_palette";
    const TITLE: &'static str = "Cancel Command Palette";
    const DESCRIPTION: &'static str = "Close the command palette without running a command.";
    const CATEGORY: &'static str = "Command Palette";
    const SEARCHABLE: bool = false;
    type Params = ();
    type Target = WidgetTarget<CommandPaletteWidget>;
}

register_action!(CancelCommandPalette, in CommandPaletteMode, CommandPaletteWidget::cancel);

struct CompleteSelectedCommand;

impl Action for CompleteSelectedCommand {
    const ID: &'static str = "keydo_command_palette.complete_selected_command";
    const TITLE: &'static str = "Complete Selected Command";
    const DESCRIPTION: &'static str =
        "Fill in the selected command's id, keeping the arguments typed.";
    const CATEGORY: &'static str = "Command Palette";
    const SEARCHABLE: bool = false;
    type Params = ();
    type Target = WidgetTarget<CommandPaletteWidget>;
}

register_action!(CompleteSelectedCommand, in CommandPaletteMode, CommandPaletteWidget::complete);

struct NextCommandItem;

impl Action for NextCommandItem {
    const ID: &'static str = "keydo_command_palette.next_command_item";
    const TITLE: &'static str = "Next Command Item";
    const DESCRIPTION: &'static str = "Move to the next command in the palette.";
    const CATEGORY: &'static str = "Command Palette";
    const SEARCHABLE: bool = false;
    type Params = ();
    type Target = WidgetTarget<CommandPaletteWidget>;
}

register_action!(NextCommandItem, in CommandPaletteMode, CommandPaletteWidget::select_next);

struct PrevCommandItem;

impl Action for PrevCommandItem {
    const ID: &'static str = "keydo_command_palette.prev_command_item";
    const TITLE: &'static str = "Previous Command Item";
    const DESCRIPTION: &'static str = "Move to the previous command in the palette.";
    const CATEGORY: &'static str = "Command Palette";
    const SEARCHABLE: bool = false;
    type Params = ();
    type Target = WidgetTarget<CommandPaletteWidget>;
}

register_action!(PrevCommandItem, in CommandPaletteMode, CommandPaletteWidget::select_prev);

struct CommandPaletteWidget {
    input: InputLine,
    /// What `matches` are the matches of.
    query: String,
    all_actions: Vec<ActionEntry>,
    action_index: HashMap<String, usize>,
    matches: Vec<usize>,
    selected: usize,
    /// Whether the selection was moved since the last search.
    is_picked: bool,
}

#[derive(Debug, Clone)]
struct ActionEntry {
    id: String,
    title: Tendril,
    category: Tendril,
    args_help: Option<Tendril>,
    bindings: Vec<BindingInfo>,
    is_plugin: bool,
    takes_args: bool,
}

/// How far words typed name an action.
struct Named<'a> {
    /// What follows the last word that names it.
    rest: &'a str,
    is_by_every_word: bool,
    /// Whether every word of its title or short id was typed, each of them whole.
    is_in_full: bool,
}

#[derive(Debug, Clone)]
struct BindingInfo {
    sequence: String,
    mode: String,
    layer: String,
    /// Empty for a binding that goes by its action's title.
    title: String,
}

impl CommandPaletteWidget {
    fn new(
        action_registry: &ActionRegistry,
        keymaps: &KeymapRegistry,
        origin_active: Option<ActiveWidget>,
        attached: &[TypeId],
    ) -> Self {
        let mut all_actions = Vec::new();
        let mut action_index = HashMap::new();
        for action in action_registry.searchable_actions() {
            if !action_is_available(action, origin_active, attached) {
                continue;
            }
            let entry = ActionEntry::from_action(action, keymaps);
            action_index.insert(entry.id.clone(), all_actions.len());
            all_actions.push(entry);
        }

        Self {
            // Enter stays bound to RunSelectedCommand.
            input: InputLine::new()
                .with_prefix("› ")
                .with_mapper(TextInputMapper::new(TextInputConfig::single_line())),
            matches: (0..all_actions.len()).collect(),
            all_actions,
            action_index,
            query: String::new(),
            selected: 0,
            is_picked: false,
        }
    }
}

fn action_is_available(
    action: &keydo_core::action::registry::RegisteredAction,
    origin_active: Option<ActiveWidget>,
    attached: &[TypeId],
) -> bool {
    match &action.kind {
        ActionKind::Plugin { .. } => true,
        ActionKind::Widget(handlers) => origin_active
            .is_some_and(|active| handlers.runs_in(active.widget_type(), active.mode())),
        ActionKind::Attachment { attachment_type, .. } => attached.contains(attachment_type),
        _ => false,
    }
}

impl CommandPaletteWidget {
    fn accept(
        &mut self,
        _payload: &(),
        ctx: &mut CtxMut<'_, Of<Self>>,
    ) -> anyhow::Result<WidgetActionOutcome<Self>> {
        let Some(action_id) = self.selected_action_id() else {
            ctx.dispatch()
                .dispatch_event::<UserNotification>(Notification::error("No command to run."));
            return Ok(WidgetActionOutcome::done());
        };

        let (query, args) = self.split_input();
        if !self.is_surely_selected(&query) {
            self.complete_action(ctx.actions());
            return Ok(WidgetActionOutcome::done());
        }
        let request = ActionRequest::command_line(command_line(&action_id, &args));
        match ctx.dispatch_request_in(ctx.origin().window_id, request) {
            Ok(()) => ctx.remove(),
            // It needs arguments, and there was nowhere to give them yet.
            Err(_) if args.is_empty() && query != action_id => self.complete_action(ctx.actions()),
            Err(err) => {
                ctx.dispatch()
                    .dispatch_event::<UserNotification>(Notification::error(err.to_string()));
            }
        }
        Ok(WidgetActionOutcome::done())
    }

    fn cancel(
        &mut self,
        _payload: &(),
        ctx: &mut CtxMut<'_, Of<Self>>,
    ) -> anyhow::Result<WidgetActionOutcome<Self>> {
        ctx.remove();
        Ok(WidgetActionOutcome::done())
    }

    fn select_next(
        &mut self,
        _payload: &(),
        _ctx: &mut CtxMut<'_, Of<Self>>,
    ) -> anyhow::Result<WidgetActionOutcome<Self>> {
        let max = self.matches.len();
        if max == 0 {
            return Ok(WidgetActionOutcome::done());
        }
        self.selected = (self.selected + 1).min(max.saturating_sub(1));
        self.is_picked = true;
        Ok(WidgetActionOutcome::done())
    }

    fn select_prev(
        &mut self,
        _payload: &(),
        _ctx: &mut CtxMut<'_, Of<Self>>,
    ) -> anyhow::Result<WidgetActionOutcome<Self>> {
        if self.selected > 0 {
            self.selected -= 1;
            self.is_picked = true;
        }
        Ok(WidgetActionOutcome::done())
    }

    fn complete(
        &mut self,
        _payload: &(),
        ctx: &mut CtxMut<'_, Of<Self>>,
    ) -> anyhow::Result<WidgetActionOutcome<Self>> {
        self.complete_action(ctx.actions());
        Ok(WidgetActionOutcome::done())
    }

    fn selected_action(&self) -> Option<&ActionEntry> {
        let index = *self.matches.get(self.selected)?;
        self.all_actions.get(index)
    }

    fn selected_action_id(&self) -> Option<String> {
        self.selected_action().map(|entry| entry.id.clone())
    }

    /// Whether `query` is enough to run the selected action without showing its command first.
    ///
    /// It is if it gives the action's id or title in full, or could mean no other action. An action
    /// picked by hand is the one meant, unless some of the words may be arguments it would lose.
    fn is_surely_selected(&self, query: &str) -> bool {
        let Some(action) = self.selected_action() else { return false };
        let is_only = |is_match: &dyn Fn(&ActionEntry) -> bool| {
            is_match(action) && self.all_actions.iter().filter(|entry| is_match(entry)).count() == 1
        };
        if self.is_id(query) {
            return self.is_picked
                || action.id == query
                || is_only(&|entry| entry.short_id() == query)
                || is_only(&|entry| entry.id.contains(query));
        }
        let named = action.named_by(query);
        if self.is_picked {
            let is_one_word = !query.contains(char::is_whitespace);
            return named.is_by_every_word || is_one_word || !action.takes_args;
        }
        if named.is_in_full {
            return named.is_by_every_word;
        }
        // `open file s` may be a file to open as well as "Open File Search".
        let is_argument =
            self.all_actions.iter().any(|entry| entry.takes_args && entry.titled_len(query) > 0);
        !is_argument && is_only(&|entry| entry.named_by(query).is_by_every_word)
    }

    /// The action whose whole title or short id `query` starts with, unless all of `query` names
    /// some action.
    fn titled_in_full(&self, query: &str) -> Option<usize> {
        if self.all_actions.iter().any(|action| action.named_by(query).is_by_every_word) {
            return None;
        }
        let titled = self.all_actions.iter().enumerate();
        titled
            .map(|(index, action)| (action.titled_len(query), index))
            .filter(|(len, _)| *len > 0)
            .max()
            .map(|(_, index)| index)
    }

    /// Whether `word` is an action's id, or looks like part of one.
    fn is_id(&self, word: &str) -> bool {
        word.contains(['.', '_']) && !word.contains(char::is_whitespace)
            || self.action_index.contains_key(word)
    }

    /// What to search for, and the arguments after it.
    ///
    /// A first word that is an action's id, or part of one, is the whole search. Other words are
    /// all searched for, since a title has spaces too.
    fn split_input(&self) -> (String, String) {
        let text = self.input.text();
        let input = text.trim();
        match input.split_once(char::is_whitespace) {
            Some((first, args)) if self.is_id(first) => {
                (first.to_string(), args.trim_start().to_string())
            }
            _ => (input.to_string(), String::new()),
        }
    }

    /// Puts the selected action's id in the input with the arguments typed for it.
    fn complete_action(&mut self, actions: &ActionRegistry) {
        let Some(action) = self.selected_action() else { return };
        let (query, mut args) = self.split_input();
        if !self.is_id(&query) {
            args = action.args_after(&action.named_by(&query), actions).to_string();
        }
        self.input.set_text(format!("{} {args}", action.id));
        self.update_matches(actions);
    }

    /// Searches again if what is searched for changed. Typing arguments leaves the selection alone.
    fn update_matches(&mut self, actions: &ActionRegistry) {
        let query = self.split_input().0;
        if query == self.query {
            return;
        }
        self.matches = if query.is_empty() {
            (0..self.all_actions.len()).collect()
        } else {
            // Actions that are not available here are found too, and dropped below.
            let limit = actions.searchable_actions().count();
            let results = match actions.search_actions(&query, limit) {
                Ok(r) => r,
                Err(err) => {
                    tracing::error!("action search failed: {err:#}");
                    Vec::new()
                }
            };
            // An id or title typed in full comes first, whatever else scores as well.
            let exact =
                self.action_index.get(&query).copied().or_else(|| self.titled_in_full(&query));
            let mut found: Vec<usize> = results
                .into_iter()
                .filter_map(|result| self.action_index.get(result.action.id.as_str()).copied())
                .filter(|index| Some(*index) != exact)
                .collect();
            if !self.is_id(&query) {
                // The search takes a short word for a typo of almost any other.
                found.sort_by_cached_key(|index| {
                    !self.all_actions[*index].named_by(&query).is_by_every_word
                });
            }
            exact.into_iter().chain(found).collect()
        };
        self.query = query;
        self.selected = 0;
        self.is_picked = false;
    }

    fn layout(area: Rect) -> [Rect; 3] {
        let [left, details] =
            Layout::horizontal([Constraint::Percentage(55), Constraint::Percentage(45)])
                .areas(area);
        let [input, list] =
            Layout::vertical([Constraint::Length(1), Constraint::Min(1)]).areas(left);
        [input, list, details]
    }
}

fn command_line(id: &str, args: &str) -> String {
    if args.is_empty() { id.to_string() } else { format!("{id} {args}") }
}

fn truncate_to_width(text: &str, max_width: usize) -> String {
    if UnicodeWidthStr::width(text) <= max_width {
        return text.to_string();
    }

    let mut width = 0;
    let mut out = String::new();
    for g in text.graphemes(true) {
        let g_width = UnicodeWidthStr::width(g);
        if width + g_width > max_width {
            break;
        }
        width += g_width;
        out.push_str(g);
    }
    out
}

fn bindings_for_action(action_id: &ActionId, keymaps: &KeymapRegistry) -> Vec<BindingInfo> {
    let mut out = Vec::new();
    for layer in keymaps.layers() {
        for binding in layer.bindings() {
            let BindingInvocation::Action(invocation) = &binding.invocation else {
                continue;
            };
            if &invocation.action() != action_id {
                continue;
            }
            out.push(BindingInfo {
                sequence: binding.sequence.to_string(),
                mode: binding.scope.title().to_string(),
                layer: layer.id().as_str().to_string(),
                title: binding.title.as_deref().unwrap_or_default().to_string(),
            });
        }
    }
    out
}

impl ActionEntry {
    /// The id without its crate.
    fn short_id(&self) -> &str {
        self.id.split_once('.').map_or(&self.id, |(_, name)| name)
    }

    /// How many of `words` are its whole title or short id, if they start with it.
    fn titled_len(&self, words: &str) -> usize {
        let (words, title) = (words.to_lowercase(), self.title.to_lowercase());
        let words: Vec<&str> = words.split_whitespace().collect();
        let title: Vec<&str> = title.split(' ').collect();
        let id: Vec<&str> = self.short_id().split('_').collect();
        let names = [title, id];
        names.iter().filter(|name| words.starts_with(name)).map(Vec::len).max().unwrap_or(0)
    }

    /// The arguments in words searched for, which are those after the title. Unless the title is
    /// there in full, they may only be a typo or from its description, so they have to parse.
    fn args_after<'a>(&self, named: &Named<'a>, actions: &ActionRegistry) -> &'a str {
        let parses = || actions.parse_command_line(&command_line(&self.id, named.rest)).is_ok();
        if named.is_in_full || parses() { named.rest } else { "" }
    }

    /// How far `words` name this action. A word does by starting a word of its title or id that no
    /// earlier one did.
    fn named_by<'a>(&self, words: &'a str) -> Named<'a> {
        let title = self.title.to_lowercase();
        let mut title: Vec<&str> = title.split(' ').collect();
        let typed = words.to_lowercase();
        let is_typed = |name: &str| typed.split_whitespace().any(|word| word == name);
        let is_in_full =
            title.iter().all(|name| is_typed(name)) || self.short_id().split('_').all(is_typed);
        // Words the title spells another way, such as `goto` and `prev`.
        let mut id: Vec<&str> =
            self.short_id().split('_').filter(|word| !title.contains(word)).collect();

        let mut is_by_every_word = true;
        let mut left = words.trim();
        // The first word was meant to find it, even by its description.
        let mut rest = left.split_once(char::is_whitespace).map_or("", |(_, rest)| rest);
        while let Some(word) = left.split_whitespace().next() {
            left = left[word.len()..].trim_start();
            let word = word.to_lowercase();
            let starts = |named: &&str| named.starts_with(&word);
            if let Some(at) = title.iter().position(starts) {
                title.remove(at);
            } else if let Some(at) = id.iter().position(starts) {
                id.remove(at);
            } else {
                is_by_every_word = false;
                continue;
            }
            rest = left;
        }
        Named { rest: rest.trim_start(), is_by_every_word, is_in_full }
    }

    fn from_action(
        action: &keydo_core::action::registry::RegisteredAction,
        keymaps: &KeymapRegistry,
    ) -> Self {
        let is_plugin = action.kind.is_plugin();
        let bindings = bindings_for_action(&action.id, keymaps);
        ActionEntry {
            id: action.id.as_str().to_string(),
            title: action.metadata.title.clone(),
            category: action.metadata.category.clone(),
            args_help: action.args_help.full.clone(),
            bindings,
            is_plugin,
            takes_args: action.params_type() != TypeId::of::<()>(),
        }
    }
}

impl Renderable for CommandPaletteWidget {
    type Mount = Focus;

    fn render(&self, area: Rect, buf: &mut Buffer, ctx: Ctx<'_, Of<Self>>) {
        let [input, list, right] = Self::layout(area);
        let input_style = ctx.runtime().theme().get(ui::TEXT);
        self.input.render_with(input, buf, |line| Line::styled(line.text, input_style));

        let border = ctx.runtime().theme().get(ui::BORDER);
        let list_block = Block::default()
            .borders(Borders::ALL)
            .border_style(border)
            .title(Span::styled("Commands", ctx.runtime().theme().get(ui::HEADING)));
        let list_area = list_block.inner(list);
        list_block.render(list, buf);

        let total_width = list_area.width;
        let column_spacing = 1u16;
        let icon_width = 2u16;
        let available = total_width.saturating_sub(icon_width + column_spacing * 2);
        let title_width = (available as usize).saturating_mul(3) / 5;
        let id_width = available.saturating_sub(title_width as u16) as usize;

        let muted = ctx.runtime().theme().get(ui::TEXT_MUTED);
        let selected = self.selected.min(self.matches.len().saturating_sub(1));
        let rows: Vec<Row> = self
            .matches
            .iter()
            .filter_map(|index| self.all_actions.get(*index))
            .enumerate()
            .map(|(row, entry)| {
                let icon = if entry.is_plugin { "P" } else { "W" };
                let title = entry.title.as_str();
                let id = entry.id.as_str();
                let title_trim = truncate_to_width(title, title_width);
                let id_trim = truncate_to_width(id, id_width);
                Row::new(vec![
                    Cell::from(icon.to_string()),
                    Cell::from(title_trim),
                    // Muted text is hard to read on the chosen row.
                    Cell::from(id_trim).style(if row == selected { Style::new() } else { muted }),
                ])
            })
            .collect();

        let mut state = TableState::default();
        if !rows.is_empty() {
            state.select(Some(selected));
        }
        let table = Table::new(
            rows,
            [
                Constraint::Length(icon_width),
                Constraint::Length(title_width as u16),
                Constraint::Length(id_width as u16),
            ],
        )
        .column_spacing(column_spacing)
        .row_highlight_style(ctx.runtime().theme().get(ui::MENU_SELECTED));
        StatefulWidget::render(table, list_area, buf, &mut state);

        let text_style = ctx.runtime().theme().get(ui::TEXT);
        let muted = ctx.runtime().theme().get(ui::TEXT_MUTED);
        let section_title = ctx.runtime().theme().get(ui::HEADING);

        let (info_title, meta_lines, help_text, bindings) =
            if let Some(info) = self.selected_action() {
                let title = info.title.as_str();
                let category = info.category.as_str();
                let action_type = if info.is_plugin { "Plugin" } else { "Widget" };

                let lines = vec![
                    Line::from(vec![
                        Span::styled("Title: ", muted),
                        Span::styled(title.to_string(), text_style),
                    ]),
                    Line::from(vec![
                        Span::styled("Category: ", muted),
                        Span::styled(category.to_string(), text_style),
                    ]),
                    Line::from(vec![
                        Span::styled("Type: ", muted),
                        Span::styled(action_type.to_string(), text_style),
                    ]),
                    Line::from(vec![
                        Span::styled("Action: ", muted),
                        Span::styled(info.id.clone(), text_style),
                    ]),
                    Line::from(Span::raw("")),
                ];

                let help = info.args_help.as_deref().unwrap_or("").to_string();
                let full_help = if help.is_empty() { format!("Usage: {}", info.id) } else { help };
                (title.to_string(), lines, full_help, info.bindings.clone())
            } else if self.all_actions.is_empty() {
                (
                    "Details".to_string(),
                    vec![Line::from(Span::styled("No actions registered.", text_style))],
                    String::new(),
                    Vec::new(),
                )
            } else {
                (
                    "Details".to_string(),
                    vec![Line::from(Span::styled("No matching action.", text_style))],
                    String::new(),
                    Vec::new(),
                )
            };

        let info_block = Block::default()
            .borders(Borders::ALL)
            .border_style(border)
            .title(Span::styled(info_title, section_title));
        let info_area = info_block.inner(right);
        info_block.render(right, buf);

        let meta_height = meta_lines.len().max(1) as u16;
        let right_layout = Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Length(meta_height), Constraint::Min(3), Constraint::Min(3)])
            .split(info_area);

        Paragraph::new(meta_lines).render(right_layout[0], buf);

        let help_block = Block::default()
            .borders(Borders::TOP)
            .border_style(border)
            .title(Span::styled("Help", section_title));
        let help_area = help_block.inner(right_layout[1]);
        help_block.render(right_layout[1], buf);
        if !help_text.is_empty() {
            Paragraph::new(help_text).render(help_area, buf);
        } else {
            Paragraph::new(Span::styled("No arguments.", muted)).render(help_area, buf);
        }

        let bindings_block = Block::default()
            .borders(Borders::TOP)
            .border_style(border)
            .title(Span::styled("Bindings", section_title));
        let bindings_area = bindings_block.inner(right_layout[2]);
        bindings_block.render(right_layout[2], buf);
        if bindings.is_empty() {
            Paragraph::new(Span::styled("No bindings.", muted)).render(bindings_area, buf);
        } else {
            let total_width = bindings_area.width;
            let column_spacing = 1u16;
            let available = total_width.saturating_sub(column_spacing.saturating_mul(3));
            let available_usize = available as usize;
            let mode_width = available_usize.saturating_mul(20) / 100;
            let sequence_width = available_usize.saturating_mul(30) / 100;
            let title_width = available_usize.saturating_mul(30) / 100;
            let layer_width = available_usize
                .saturating_sub(mode_width)
                .saturating_sub(sequence_width)
                .saturating_sub(title_width);

            let header = Row::new(vec![
                Cell::from("Mode"),
                Cell::from("Sequence"),
                Cell::from("Title"),
                Cell::from("Layer"),
            ])
            .style(section_title);

            let rows: Vec<Row> = bindings
                .iter()
                .map(|binding| {
                    let mode = truncate_to_width(&binding.mode, mode_width);
                    let sequence = truncate_to_width(&binding.sequence, sequence_width);
                    let layer = truncate_to_width(&binding.layer, layer_width);
                    let title = truncate_to_width(&binding.title, title_width);
                    Row::new(vec![
                        Cell::from(mode),
                        Cell::from(sequence),
                        Cell::from(title),
                        Cell::from(layer).style(muted),
                    ])
                })
                .collect();

            let table = Table::new(
                rows,
                [
                    Constraint::Length(mode_width as u16),
                    Constraint::Length(sequence_width as u16),
                    Constraint::Length(title_width as u16),
                    Constraint::Length(layer_width as u16),
                ],
            )
            .column_spacing(column_spacing)
            .header(header);
            let mut state = TableState::default();
            StatefulWidget::render(table, bindings_area, buf, &mut state);
        }
    }
}

impl Focusable for CommandPaletteWidget {
    fn cursor(&self, area: Rect, _ctx: Ctx<'_, Of<Self>>) -> Option<Cursor> {
        let [input, ..] = Self::layout(area);
        self.input.cursor(input)
    }

    fn handle_input(&mut self, input: &TerminalInput, ctx: &mut CtxMut<'_, Of<Self>>) {
        if self.input.edit(input, &ctx.config().editor) {
            self.update_matches(ctx.actions());
        }
    }
}

pub struct CommandPalettePlugin;

impl Default for CommandPalettePlugin {
    fn default() -> Self {
        Self::new()
    }
}

impl CommandPalettePlugin {
    pub fn new() -> Self {
        Self
    }

    fn open(&mut self, _payload: &(), ctx: &mut CtxMut<'_, InWindow>) -> anyhow::Result<()> {
        let mut command = std::process::Command::new("kdc");
        command.arg("--action");
        command.arg(ShowCommandPalette::ID);
        command.add_server_arg(ctx.read_only());
        command.add_origin_window_arg(ctx.read_only());
        command.run_in_pane(ctx.read_only(), LaunchMode::Float)?;
        Ok(())
    }

    fn show(&mut self, _payload: &(), ctx: &mut CtxMut<'_, InWindow>) -> anyhow::Result<()> {
        let origin = *ctx.origin();
        let origin_active = origin.active_widget.or(Some(ctx.focused_widget()));
        let attached: Vec<TypeId> = match (origin_active, ctx.window_by_id(origin.window_id)) {
            (Some(host), Some(window)) => window.live_attachment_types(host.id()).collect(),
            _ => Vec::new(),
        };
        let widget =
            CommandPaletteWidget::new(ctx.actions(), ctx.keymaps(), origin_active, &attached);
        let widget_handle = ctx.set_main::<CommandPaletteMode>(widget);
        ctx.set_focus(widget_handle);
        Ok(())
    }
}

impl Plugin for CommandPalettePlugin {
    type Requires = ();

    fn setup(&mut self, registrar: &mut PluginRegistrar<'_, Self>) -> anyhow::Result<()> {
        let layer = registrar.default_keys();
        layer.bind::<CommandPaletteMode>().action::<RunSelectedCommand>().keys("Enter");
        layer.bind::<CommandPaletteMode>().action::<CancelCommandPalette>().keys("Esc");
        layer.bind::<CommandPaletteMode>().action::<CompleteSelectedCommand>().keys("Tab");
        layer.bind::<CommandPaletteMode>().action::<CompleteSelectedCommand>().keys("Shift+Tab");
        layer.bind::<CommandPaletteMode>().action::<NextCommandItem>().keys("Down");
        layer.bind::<CommandPaletteMode>().action::<PrevCommandItem>().keys("Up");

        Ok(())
    }
}

#[cfg(test)]
mod tests;
