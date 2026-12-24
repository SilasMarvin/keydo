use std::any::TypeId;
use std::collections::HashMap;

use keydo_core::Tendril;
use keydo_core::action::ActionId;
use keydo_core::action::WidgetActionOutcome;
use keydo_core::action::alias::Alias;
use keydo_core::action::registry::ActionKind;
use keydo_core::action::registry::ActionRegistry;
use keydo_core::action::request::ActionRequest;
use keydo_core::catalog::Catalog;
use keydo_core::catalog::Entry;
use keydo_core::context::Ctx;
use keydo_core::context::CtxMut;
use keydo_core::context::Of;
use keydo_core::input::TextInputConfig;
use keydo_core::input::TextInputMapper;
use keydo_core::keymap::BindingInvocation;
use keydo_core::keymap::KeymapRegistry;
use keydo_core::notification::Notification;
use keydo_core::notification::UserNotification;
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
use keydo_core::term::TerminalInput;
use keydo_core::theme::ui;
use keydo_core::tui::widget::Focus;
use keydo_core::tui::widget::Focusable;
use keydo_core::tui::widget::Renderable;
use keydo_core::tui::widget::cursor::Cursor;
use keydo_core::tui::widget::input_line::InputLine;
use keydo_core::window::handle::ActiveWidget;
use keydo_stdx::error::with_causes;
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

use crate::ranking::rank;

pub(crate) struct CommandPaletteWidget {
    input: InputLine,
    all_actions: Vec<ActionEntry>,
    /// Each action's index in `all_actions`, by its id lowercased.
    action_index: HashMap<String, usize>,
    /// Each alias and the id it stands for, whether or not that action can run here.
    aliases: HashMap<String, String>,
    matches: Vec<usize>,
    selected: usize,
}

#[derive(Debug, Clone)]
pub(crate) struct ActionEntry {
    pub(crate) id: String,
    title: Tendril,
    aliases: Vec<String>,
    category: Tendril,
    args_help: Option<Tendril>,
    bindings: Vec<BindingInfo>,
    is_plugin: bool,
    /// The id and title, as a query is matched against them first.
    pub(crate) name: String,
    /// The name, category, description, usage and full help, matched when the name is not.
    pub(crate) details: String,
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
    pub(crate) fn new(
        action_registry: &ActionRegistry,
        keymaps: &KeymapRegistry,
        origin_active: Option<ActiveWidget>,
        attached: &[TypeId],
    ) -> Self {
        let entries = action_registry
            .searchable_actions()
            .filter(|action| action_is_available(action, origin_active, attached))
            .map(|action| ActionEntry::from_action(action, keymaps))
            .collect();
        Self::from_entries(entries)
    }

    /// A palette offering `all_actions`, looked up by lowercased id.
    fn from_entries(all_actions: Vec<ActionEntry>) -> Self {
        let action_index = all_actions
            .iter()
            .enumerate()
            .map(|(index, entry)| (entry.id.to_ascii_lowercase(), index))
            .collect();
        let mut widget = Self {
            // Enter stays bound to RunSelectedCommand.
            input: InputLine::new()
                .with_prefix("› ")
                .with_mapper(TextInputMapper::new(TextInputConfig::single_line())),
            all_actions,
            action_index,
            aliases: HashMap::new(),
            matches: Vec::new(),
            selected: 0,
        };
        widget.update_matches();
        widget
    }

    pub(crate) fn add_aliases(&mut self, aliases: &Catalog<Alias>) {
        for alias in aliases.iter() {
            let (name, id) = (alias.name().to_owned(), alias.action().as_str());
            if let Some(&index) = self.action_index.get(&id.to_ascii_lowercase()) {
                self.all_actions[index].aliases.push(name.clone());
            }
            self.aliases.insert(name, id.to_owned());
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
        ActionKind::Attachment(handlers) => attached.contains(&handlers.attachment_type()),
        _ => false,
    }
}

impl CommandPaletteWidget {
    pub(crate) fn accept(
        &mut self,
        _payload: &(),
        ctx: &mut CtxMut<'_, Of<Self>>,
    ) -> anyhow::Result<WidgetActionOutcome<Self>> {
        let Some(command_line) = self.accepted_command_line() else {
            ctx.dispatch()
                .dispatch_event::<UserNotification>(Notification::error("No command to run."));
            return Ok(WidgetActionOutcome::done());
        };

        let request = ActionRequest::command_line(command_line);
        match ctx.dispatch_request_in(ctx.origin().window_id, request) {
            Ok(()) => ctx.remove(),
            Err(err) => {
                ctx.dispatch()
                    .dispatch_event::<UserNotification>(Notification::error(with_causes(&err)));
            }
        }
        Ok(WidgetActionOutcome::done())
    }

    pub(crate) fn cancel(
        &mut self,
        _payload: &(),
        ctx: &mut CtxMut<'_, Of<Self>>,
    ) -> anyhow::Result<WidgetActionOutcome<Self>> {
        ctx.remove();
        Ok(WidgetActionOutcome::done())
    }

    pub(crate) fn select_next(
        &mut self,
        _payload: &(),
        _ctx: &mut CtxMut<'_, Of<Self>>,
    ) -> anyhow::Result<WidgetActionOutcome<Self>> {
        let max = self.matches.len();
        if max == 0 {
            return Ok(WidgetActionOutcome::done());
        }
        self.selected = (self.selected + 1).min(max.saturating_sub(1));
        Ok(WidgetActionOutcome::done())
    }

    pub(crate) fn select_prev(
        &mut self,
        _payload: &(),
        _ctx: &mut CtxMut<'_, Of<Self>>,
    ) -> anyhow::Result<WidgetActionOutcome<Self>> {
        if self.selected > 0 {
            self.selected -= 1;
        }
        Ok(WidgetActionOutcome::done())
    }

    pub(crate) fn complete(
        &mut self,
        _payload: &(),
        _ctx: &mut CtxMut<'_, Of<Self>>,
    ) -> anyhow::Result<WidgetActionOutcome<Self>> {
        self.complete_selected();
        Ok(WidgetActionOutcome::done())
    }

    /// Completes the input to the selected action's id, keeping the arguments typed after it.
    fn complete_selected(&mut self) {
        if let Some(action_id) = self.selected_action_id() {
            let (_, args) = self.split_input();
            self.input.set_text(format!("{action_id} {args}"));
            self.update_matches();
            self.selected = 0;
        }
    }

    /// The command line accepting runs: the selected action, with the arguments typed after the
    /// id or part of one.
    fn accepted_command_line(&self) -> Option<String> {
        let action_id = self.selected_action_id()?;
        let (_, args) = self.split_input();
        Some(if args.is_empty() { action_id } else { format!("{action_id} {args}") })
    }

    fn selected_action(&self) -> Option<&ActionEntry> {
        let index = *self.matches.get(self.selected)?;
        self.all_actions.get(index)
    }

    fn selected_action_id(&self) -> Option<String> {
        self.selected_action().map(|entry| entry.id.clone())
    }

    fn update_matches(&mut self) {
        let (query, _) = self.split_input();
        self.matches = match self.aliases.get(&query) {
            // Nothing else is listed, or Enter would run it when the action cannot run here.
            Some(id) => {
                self.action_index.get(&id.to_ascii_lowercase()).copied().into_iter().collect()
            }
            None => rank(&self.all_actions, &query),
        };
        if self.selected >= self.matches.len() {
            self.selected = 0;
        }
    }

    /// What to search for, and the arguments after it.
    ///
    /// Only an id, part of one or an alias has arguments after it; an id named in any case is
    /// searched for as registered. Any other words are all searched for, since a title has spaces
    /// too.
    fn split_input(&self) -> (String, String) {
        let text = self.input.text();
        let input = text.trim();
        let (first, rest) = input.split_once(char::is_whitespace).unwrap_or((input, ""));
        let rest = rest.trim_start().to_string();
        if let Some(&index) = self.action_index.get(&first.to_ascii_lowercase()) {
            (self.all_actions[index].id.clone(), rest)
        } else if first.contains(['.', '_']) || self.aliases.contains_key(first) {
            (first.to_string(), rest)
        } else {
            (input.to_string(), String::new())
        }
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
    fn from_action(
        action: &keydo_core::action::registry::RegisteredAction,
        keymaps: &KeymapRegistry,
    ) -> Self {
        let entry = Self::new(
            action.id.as_str(),
            action.metadata.title.clone(),
            action.metadata.category.clone(),
            action.args_help.full.clone(),
            [&action.metadata.description, &action.args_help.usage],
        );
        ActionEntry {
            bindings: bindings_for_action(&action.id, keymaps),
            is_plugin: action.kind.is_plugin(),
            ..entry
        }
    }

    /// An entry with no bindings, matched by its fields and also by `searched`: the description and
    /// usage, which it does not show.
    pub(crate) fn new(
        id: &str,
        title: Tendril,
        category: Tendril,
        args_help: Option<Tendril>,
        searched: [&str; 2],
    ) -> Self {
        let name = format!("{id} {title}");
        let help = args_help.as_deref().unwrap_or("");
        let [description, usage] = searched;
        let details = format!("{name} {category} {description} {usage} {help}");
        ActionEntry {
            id: id.to_string(),
            title,
            aliases: Vec::new(),
            category,
            args_help,
            bindings: Vec::new(),
            is_plugin: false,
            name,
            details,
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

                let mut lines = vec![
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
                ];
                if !info.aliases.is_empty() {
                    lines.push(Line::from(vec![
                        Span::styled("Aliases: ", muted),
                        Span::styled(info.aliases.join(", "), text_style),
                    ]));
                }
                lines.push(Line::from(Span::raw("")));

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
            self.update_matches();
            self.selected = 0;
        }
    }
}

#[cfg(test)]
mod tests;
