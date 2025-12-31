use std::sync::Arc;
use std::time::Instant;

use anyhow::Context as _;
use clap::Parser;
use clap::ValueEnum;
use ignore::WalkBuilder;
use keydo_core::action::ActionRequest;
use keydo_core::action::KeydoAction;
use keydo_core::action::ParsedActionParams;
use keydo_core::action::PluginTarget;
use keydo_core::action::WidgetTarget;
use keydo_core::command::CommandExt;
use keydo_core::command::LaunchMode;
use keydo_core::context::ExecutionContext;
use keydo_core::event::KeydoEvent;
use keydo_core::keymap::LayerId;
use keydo_core::mode::Mode;
use keydo_core::mode::ModeId;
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
use nucleo::Config;
use nucleo::Injector;
use nucleo::Nucleo;
use nucleo::pattern::CaseMatching;
use nucleo::pattern::Normalization;
use ratatui::buffer::Buffer;
use ratatui::layout::Constraint;
use ratatui::layout::Direction;
use ratatui::layout::Layout;
use ratatui::layout::Rect;
use ratatui::prelude::Widget;
use ratatui::style::Style;
use ratatui::style::Stylize;
use ratatui::widgets::Block;
use ratatui::widgets::Borders;
use ratatui::widgets::List;
use ratatui::widgets::ListItem;
use ratatui::widgets::ListState;
use ratatui::widgets::Paragraph;
use ratatui::widgets::StatefulWidget;
use serde::Deserialize;
use serde::Serialize;
use shlex::try_quote as shlex_try_quote;

const FINDER_MODE: &str = "keydo_finder.finder";

pub struct FinderMode;

impl Mode for FinderMode {
    const ID: &'static str = FINDER_MODE;
    const TITLE: &'static str = "Finder";
    const DESCRIPTION: &'static str = "Modal context for the finder widget.";
    type Widget = FinderWidget;
}

pub struct OpenFinder;

impl KeydoAction for OpenFinder {
    const ID: &'static str = "keydo_finder.open";
    const TITLE: &'static str = "Open Finder";
    const DESCRIPTION: &'static str = "Open the finder widget in a floating client.";
    const CATEGORY: &'static str = "Finder";
    type Params = ();
    type Target = PluginTarget<FinderPlugin>;
}

register_action!(OpenFinder, FinderPlugin::open);

pub struct ShowFinder;

#[derive(Debug, Parser, Serialize, Deserialize)]
pub struct ShowFinderArgs {
    #[arg(long)]
    parent_window: u64,
}

impl KeydoAction for ShowFinder {
    const ID: &'static str = "keydo_finder.show";
    const TITLE: &'static str = "Show Finder";
    const DESCRIPTION: &'static str = "Show the finder widget in the current window.";
    const CATEGORY: &'static str = "Finder";
    type Params = ParsedActionParams<ShowFinderArgs>;
    type Target = PluginTarget<FinderPlugin>;
}

register_action!(ShowFinder, FinderPlugin::show);

#[derive(Debug, Clone, Copy, Serialize, Deserialize, ValueEnum)]
pub enum FinderOpenTarget {
    Current,
    NewPane,
}

#[derive(Debug, Parser, Serialize, Deserialize)]
pub struct OpenFinderSelectionArgs {
    #[arg(long, value_enum)]
    target: FinderOpenTarget,
}

pub struct OpenFinderSelection;

impl KeydoAction for OpenFinderSelection {
    const ID: &'static str = "keydo_finder.open_selection";
    const TITLE: &'static str = "Open Finder Selection";
    const DESCRIPTION: &'static str =
        "Open the selected finder entry in the current window or a new pane.";
    const CATEGORY: &'static str = "Finder";
    type Params = ParsedActionParams<OpenFinderSelectionArgs>;
    type Target = WidgetTarget<FinderWidget>;
}

register_widget_action_in!(OpenFinderSelection, FinderMode, FinderWidget::open_selected);

pub struct NextFinderMatch;

impl KeydoAction for NextFinderMatch {
    const ID: &'static str = "keydo_finder.next_match";
    const TITLE: &'static str = "Next Finder Match";
    const DESCRIPTION: &'static str = "Move selection to the next finder match.";
    const CATEGORY: &'static str = "Finder";
    type Params = ();
    type Target = WidgetTarget<FinderWidget>;
}

register_widget_action_in!(NextFinderMatch, FinderMode, FinderWidget::select_next);

pub struct PrevFinderMatch;

impl KeydoAction for PrevFinderMatch {
    const ID: &'static str = "keydo_finder.prev_match";
    const TITLE: &'static str = "Previous Finder Match";
    const DESCRIPTION: &'static str = "Move selection to the previous finder match.";
    const CATEGORY: &'static str = "Finder";
    type Params = ();
    type Target = WidgetTarget<FinderWidget>;
}

register_widget_action_in!(PrevFinderMatch, FinderMode, FinderWidget::select_prev);

pub struct FinderWidget {
    parent_window_id: u64,
    input: InputLine,
    matcher: Nucleo<FinderItem>,
    _injector: Injector<FinderItem>,
    last_query: String,
    selected: usize,
    _refresh_dispatch: keydo_core::dispatch::DispatchBus,
}

impl FocusWidget for FinderWidget {
    fn render(&mut self, area: Rect, buf: &mut Buffer, _ctx: &FocusRenderContext) {
        let _ = self.matcher.tick(10);

        let outer = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([Constraint::Percentage(45), Constraint::Percentage(55)])
            .split(area);
        let left = outer[0];
        let right = outer[1];

        let left_layout = Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Length(1), Constraint::Min(1)])
            .split(left);
        self.input.render(left_layout[0], buf, _ctx);

        let list_block = Block::default().borders(Borders::ALL).title("Files");
        let list_area = list_block.inner(left_layout[1]);
        list_block.render(left_layout[1], buf);

        let snapshot = self.matcher.snapshot();
        let items: Vec<ListItem> = snapshot
            .matched_items(0..)
            .map(|item| ListItem::new(item.data.display.as_str()))
            .collect();

        let mut state = ListState::default();
        if !items.is_empty() {
            let selected = self.selected.min(items.len().saturating_sub(1));
            state.select(Some(selected));
        }
        let list = List::new(items).highlight_style(Style::default().reversed());
        StatefulWidget::render(list, list_area, buf, &mut state);

        let message = format!(
            "Finder (stub) — parent window {parent_id} | items {items} | matches {matches}",
            parent_id = self.parent_window_id,
            items = snapshot.item_count(),
            matches = snapshot.matched_item_count()
        );
        Paragraph::new(message).render(right, buf);
    }

    fn cursor(&self, area: Rect, ctx: &FocusRenderContext) -> Option<Cursor> {
        let layout = Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Length(1), Constraint::Min(1)])
            .split(area);
        FocusWidget::cursor(&self.input, layout[0], ctx)
    }

    fn handle_input(&mut self, input: &TerminalInput, ctx: &mut InputContext) -> InputResult {
        if let InputResult::Handled = self.input.handle_input(input, ctx) {
            let query = self.input.text();
            let append = query.starts_with(&self.last_query);
            self.matcher.pattern.reparse(
                0,
                &query,
                CaseMatching::Smart,
                Normalization::Smart,
                append,
            );
            self.last_query = query;
            return InputResult::Handled;
        }

        InputResult::NotHandled
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
}

impl FinderWidget {
    fn new(
        parent_window_id: u64,
        items: Vec<FinderItem>,
        refresh_dispatch: keydo_core::dispatch::DispatchBus,
    ) -> Self {
        let notify = Arc::new(|| {});
        let mut matcher = Nucleo::new(Config::DEFAULT.match_paths(), notify, None, 1);
        matcher.pattern.reparse(0, "", CaseMatching::Smart, Normalization::Smart, true);
        let injector = matcher.injector();
        for item in items.iter().cloned() {
            injector.push(item, |item, cols| {
                cols[0] = item.display.clone().into();
            });
        }
        let injector_for_walk = injector.clone();
        let refresh_dispatch_for_thread = refresh_dispatch.clone();
        std::thread::spawn(move || {
            // TODO: Use workspace roots once they exist in the editor core.
            let root = match std::env::current_dir() {
                Ok(root) => root,
                Err(err) => {
                    tracing::error!("Finder: failed to read current dir: {err}");
                    return;
                }
            };
            let walker = WalkBuilder::new(root)
                // TODO: Make this configurable once we have user options.
                .standard_filters(true)
                .build();
            let mut last_refresh = Instant::now();
            let mut injected_since_refresh: u64 = 0;
            for entry in walker {
                let entry = match entry {
                    Ok(entry) => entry,
                    Err(err) => {
                        tracing::warn!("Finder: ignore walk error: {err}");
                        continue;
                    }
                };
                if !entry.file_type().map(|ft| ft.is_file()).unwrap_or(false) {
                    continue;
                }
                let path = entry.path().to_path_buf();
                let display = path.to_string_lossy().to_string();
                let item = FinderItem { path, display };
                injector_for_walk.push(item, |item, cols| {
                    cols[0] = item.display.clone().into();
                });
                injected_since_refresh += 1;
                if injected_since_refresh >= 250 || last_refresh.elapsed().as_millis() >= 50 {
                    refresh_dispatch_for_thread.dispatch_event::<FinderRefresh>(());
                    injected_since_refresh = 0;
                    last_refresh = Instant::now();
                }
            }
            refresh_dispatch_for_thread.dispatch_event::<FinderRefresh>(());
        });
        Self {
            parent_window_id,
            input: InputLine::new().with_prefix("› "),
            matcher,
            _injector: injector,
            last_query: String::new(),
            selected: 0,
            _refresh_dispatch: refresh_dispatch,
        }
    }

    fn open_selected(
        &mut self,
        widget_id: WidgetId,
        payload: &ParsedActionParams<OpenFinderSelectionArgs>,
        ctx: &mut InputContext<'_>,
    ) -> anyhow::Result<()> {
        let Some(item) = self.selected_item() else {
            ctx.window_ops().remove_widget(widget_id);
            return Ok(());
        };

        match payload.params.target {
            FinderOpenTarget::Current => self.open_in_current(ctx, &item)?,
            FinderOpenTarget::NewPane => self.open_in_new_pane(ctx, &item)?,
        }

        ctx.window_ops().remove_widget(widget_id);
        Ok(())
    }

    fn select_next(
        &mut self,
        _widget_id: WidgetId,
        _payload: &(),
        _ctx: &mut InputContext<'_>,
    ) -> anyhow::Result<()> {
        let max = self.matcher.snapshot().matched_item_count() as usize;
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

    fn selected_item(&self) -> Option<FinderItem> {
        let snapshot = self.matcher.snapshot();
        snapshot.matched_items(0..).nth(self.selected).map(|item| item.data.clone())
    }

    fn open_in_current(&self, ctx: &mut InputContext<'_>, item: &FinderItem) -> anyhow::Result<()> {
        let path = item.path.to_string_lossy();
        let quoted = shlex_try_quote(path.as_ref())
            .with_context(|| "Failed to quote finder selection path")?;
        let command_line = format!("keydo_core_actions.open_file {}", quoted);

        ctx.dispatch_action_to_window(
            self.parent_window_id,
            ActionRequest::command_line(command_line),
        )?;

        Ok(())
    }

    fn open_in_new_pane(
        &self,
        ctx: &mut InputContext<'_>,
        item: &FinderItem,
    ) -> anyhow::Result<()> {
        let mut command = std::process::Command::new("kdc");
        command.arg("run");
        command.arg("--server");
        command.arg(ctx.server_id().to_string());
        command.arg(item.path.as_os_str());
        command.run_in_pane(ctx, LaunchMode::NewPane)?;
        Ok(())
    }
}

#[derive(Debug, Clone)]
struct FinderItem {
    path: std::path::PathBuf,
    display: String,
}

struct FinderRefresh;

impl KeydoEvent for FinderRefresh {
    type Payload = ();
}

pub struct FinderPlugin;

impl FinderPlugin {
    pub fn new() -> Self {
        Self
    }

    fn open(&mut self, _payload: &(), ctx: &mut PluginExecutionContext) -> PluginResult {
        let mut command = std::process::Command::new("kdc");
        command.arg("run");
        command.arg("--server");
        command.arg(ctx.server_id().to_string());
        command.arg("--action");
        command.arg(format!("keydo_finder.show --parent-window {}", ctx.window().window_id));
        command.run_in_pane(ctx, LaunchMode::Float)?;
        Ok(())
    }

    fn show(
        &mut self,
        payload: &ParsedActionParams<ShowFinderArgs>,
        ctx: &mut PluginExecutionContext,
    ) -> PluginResult {
        let parent_window_id = payload.params.parent_window;
        let refresh_dispatch = ctx.dispatch_bus().clone();
        let widget_handle = ctx.window_ops().set_main_focus::<FinderMode>(FinderWidget::new(
            parent_window_id,
            Vec::new(),
            refresh_dispatch,
        ));
        ctx.window_ops().set_focus::<FinderMode>(widget_handle)?;
        ctx.dispatch_bus().request_exit_on_mode_change_from(ModeId::new(FINDER_MODE));
        Ok(())
    }
}

impl Plugin for FinderPlugin {
    fn setup(&mut self, registrar: &mut PluginRegistrar<'_, Self>) -> PluginResult {
        // TODO: Figure out a consistent system for having default key bindings and allowing users
        // to disable default key bindings.
        let layer = registrar.keymaps_mut().push_layer(LayerId::new("keydo_finder.defaults"), 10);
        layer
            .bind::<FinderMode>()
            .action_with_payload::<OpenFinderSelection, _>(OpenFinderSelectionArgs {
                target: FinderOpenTarget::Current,
            })
            .keys("Enter");
        layer
            .bind::<FinderMode>()
            .action_with_payload::<OpenFinderSelection, _>(OpenFinderSelectionArgs {
                target: FinderOpenTarget::NewPane,
            })
            .keys("Ctrl+v");
        layer.bind::<FinderMode>().action::<NextFinderMatch>().keys("Down");
        layer.bind::<FinderMode>().action::<PrevFinderMatch>().keys("Up");
        Ok(())
    }
}
