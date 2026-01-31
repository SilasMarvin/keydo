use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;
use std::time::Instant;

use clap::Parser;
use clap::ValueEnum;
use ignore::WalkBuilder;
use keydo_core::action::ActionRequest;
use keydo_core::action::ParsedActionParams;
use keydo_core::buffer::core::Buffer as KeydoBuffer;
use keydo_core::buffer::core::BufferSource;
use keydo_core::buffer::core::FileLoad;
use keydo_core::buffer::store::BufferHandle;
use keydo_core::buffer::tags;
use keydo_core::command::CommandExt;
use keydo_core::command::LaunchMode;
use keydo_core::context::ExecutionContext;
use keydo_core::context::insert_buffer;
use keydo_core::mode::register_mode;
use keydo_core::plugin::deps::anyhow;
use keydo_core::plugin::deps::ratatui::buffer::Buffer as TuiBuffer;
use keydo_core::plugin::deps::ratatui::layout::Constraint;
use keydo_core::plugin::deps::ratatui::layout::Direction;
use keydo_core::plugin::deps::ratatui::layout::Layout;
use keydo_core::plugin::deps::ratatui::layout::Rect;
use keydo_core::plugin::deps::ratatui::prelude::Widget;
use keydo_core::plugin::deps::ratatui::style::Style;
use keydo_core::plugin::deps::ratatui::widgets::Block;
use keydo_core::plugin::deps::ratatui::widgets::Borders;
use keydo_core::plugin::deps::ratatui::widgets::List;
use keydo_core::plugin::deps::ratatui::widgets::ListItem;
use keydo_core::plugin::deps::ratatui::widgets::ListState;
use keydo_core::plugin::deps::ratatui::widgets::Paragraph;
use keydo_core::plugin::deps::ratatui::widgets::StatefulWidget;
use keydo_core::plugin::deps::tracing;
use keydo_core::tui::widget::Focusable;
use keydo_core::tui::widget::InputContext;
use keydo_core::tui::widget::RenderContext;
use keydo_core::tui::widget::Renderable;
use keydo_core::tui::widget::WidgetId;
use keydo_core::tui::widget::cursor::Cursor;
use keydo_core::tui::widget::document::Document;
use keydo_core::tui::widget::input_line::InputLine;
use keydo_core::window::WindowOps;
use keydo_core_actions::OpenFile;
use keydo_core_actions::OpenFileArgs;
use nucleo::Config;
use nucleo::Injector;
use nucleo::Nucleo;
use nucleo::pattern::CaseMatching;
use nucleo::pattern::Normalization;
use serde::Deserialize;
use serde::Serialize;

use crate::FINDER_MODE;
use crate::preview::FinderRefresh;
use crate::preview::PreviewWorker;

pub struct FinderMode;

register_mode! {
    FinderMode {
        const ID: &'static str = FINDER_MODE;
        const TITLE: &'static str = "Finder";
        const DESCRIPTION: &'static str = "Modal context for the finder widget.";
        type Widget = FinderWidget;
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, ValueEnum)]
pub enum FinderOpenTarget {
    Current,
    NewPane,
}

#[derive(Debug, Parser, Serialize, Deserialize)]
pub struct OpenFinderSelectionArgs {
    #[arg(long, value_enum)]
    pub target: FinderOpenTarget,
}

pub struct FinderWidget {
    origin_window_id: u64,
    input: InputLine,
    matcher: Nucleo<FinderItem>,
    _injector: Injector<FinderItem>,
    last_query: String,
    selected: usize,
    preview: PreviewState,
    preview_target: Option<std::path::PathBuf>,
    preview_worker: PreviewWorker,
    _refresh_dispatch: keydo_core::dispatch::DispatchBus,
    refresh_pending: Arc<AtomicBool>,
}

impl Renderable for FinderWidget {
    fn render(&mut self, area: Rect, buf: &mut TuiBuffer, ctx: &RenderContext) {
        self.refresh_pending.store(false, Ordering::Release);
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
        self.input.render(left_layout[0], buf, ctx);
        let input_style = ctx.runtime().theme().get("ui.text.focus");
        buf.set_style(left_layout[0], input_style);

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

        let selected_item = self.selected_item();
        self.update_preview_target(selected_item.as_ref());

        let mut preview_title = String::from("Preview");
        if let Some(path) = self.preview_target.as_ref() {
            preview_title = format!("Preview — {}", path.display());
        }
        match &self.preview {
            PreviewState::Loading => preview_title.push_str(" (loading)"),
            PreviewState::Ready { truncated, .. } if *truncated => {
                preview_title.push_str(" (truncated)");
            }
            PreviewState::Binary => preview_title.push_str(" (binary)"),
            PreviewState::Error(_) => preview_title.push_str(" (error)"),
            PreviewState::Idle | PreviewState::Ready { .. } => {}
        }

        let preview_block = Block::default().borders(Borders::ALL).title(preview_title);
        let preview_area = preview_block.inner(right);
        preview_block.render(right, buf);
        match &mut self.preview {
            PreviewState::Idle => {
                Paragraph::new("No selection.").render(preview_area, buf);
            }
            PreviewState::Loading => {
                Paragraph::new("Loading preview…").render(preview_area, buf);
            }
            PreviewState::Binary => {
                Paragraph::new("Binary file (preview disabled).").render(preview_area, buf);
            }
            PreviewState::Error(message) => {
                Paragraph::new(message.as_str()).render(preview_area, buf);
            }
            PreviewState::Ready { document, handle, .. } => {
                let _ = handle.id();
                document.render_with_context(preview_area, buf, ctx);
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

impl Focusable for FinderWidget {
    fn cursor(&self, area: Rect, ctx: &RenderContext) -> Option<Cursor> {
        let layout = Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Length(1), Constraint::Min(1)])
            .split(area);
        self.input.cursor(layout[0], ctx)
    }

    fn handle_input(
        &mut self,
        input: &keydo_core::term::TerminalInput,
        ctx: &mut InputContext,
    ) -> keydo_core::term::InputResult {
        if let keydo_core::term::InputResult::Handled = self.input.handle_input(input, ctx) {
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
            self.selected = 0;
            return keydo_core::term::InputResult::Handled;
        }

        keydo_core::term::InputResult::NotHandled
    }
}

impl FinderWidget {
    pub fn new(
        origin_window_id: u64,
        items: Vec<FinderItem>,
        root: std::path::PathBuf,
        refresh_dispatch: keydo_core::dispatch::DispatchBus,
    ) -> Self {
        let refresh_pending = Arc::new(AtomicBool::new(false));
        let notify_pending = Arc::clone(&refresh_pending);
        let notify_dispatch = refresh_dispatch.clone();
        let notify = Arc::new(move || {
            if !notify_pending.swap(true, Ordering::AcqRel) {
                notify_dispatch.dispatch_event::<FinderRefresh>(());
            }
        });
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
            origin_window_id,
            input: InputLine::new().with_prefix("› "),
            matcher,
            _injector: injector,
            last_query: String::new(),
            selected: 0,
            preview: PreviewState::Idle,
            preview_target: None,
            preview_worker: PreviewWorker::new(refresh_dispatch.clone()),
            _refresh_dispatch: refresh_dispatch,
            refresh_pending,
        }
    }

    pub fn open_selected(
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

    pub fn on_refresh(&mut self, _payload: &(), ctx: &mut InputContext<'_>) -> anyhow::Result<()> {
        self.apply_preview_updates(ctx)?;
        Ok(())
    }

    pub fn select_next(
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

    pub fn select_prev(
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
        let request =
            ActionRequest::typed_plugin::<OpenFile, _>(OpenFileArgs { path: item.path.clone() })?;
        if let Some(invocation) = request.resolve(ctx.action_registry())? {
            ctx.dispatch().dispatch_action_to(self.origin_window_id, invocation);
        }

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

    fn update_preview_target(&mut self, selected: Option<&FinderItem>) {
        let next_target = selected.map(|item| item.path.clone());
        if self.preview_target == next_target {
            return;
        }

        self.preview_target = next_target.clone();
        let generation = self.preview_worker.next_generation();

        if let Some(path) = next_target {
            self.preview = PreviewState::Loading;
            self.preview_worker.request_preview(path, generation);
        } else {
            self.preview = PreviewState::Idle;
        }
    }

    fn apply_preview_updates(&mut self, ctx: &mut InputContext<'_>) -> anyhow::Result<()> {
        let result = self.preview_worker.take_latest();
        let Some(result) = result else {
            return Ok(());
        };

        if let Some(message) = result.error {
            self.preview = PreviewState::Error(message);
            return Ok(());
        }

        if result.binary {
            self.preview = PreviewState::Binary;
            return Ok(());
        }

        let rope = ropey::Rope::from_str(&result.text);
        let path = self.preview_target.clone();
        let line_range = 0..rope.len_lines();
        let load = FileLoad::Partial { line_range, truncated: result.truncated };
        let source = path
            .as_ref()
            .map(|path| BufferSource::File { path: path.clone(), load })
            .unwrap_or_else(|| BufferSource::Memory { name: "preview".to_string() });
        let mut buffer =
            KeydoBuffer::from_rope_with_source(source, rope, Some(ctx.runtime().syntax_loader()));
        buffer.insert_tag(tags::PREVIEW);
        let handle = insert_buffer(ctx, buffer, false)?;
        let buffer_id = handle.id();
        let buffer_arc = ctx.buffers().get(buffer_id).expect("preview buffer inserted");
        let document = Document::new(buffer_arc);
        self.preview = PreviewState::Ready { document, handle, truncated: result.truncated };
        Ok(())
    }
}

#[derive(Debug, Clone)]
pub struct FinderItem {
    path: std::path::PathBuf,
    display: String,
}

enum PreviewState {
    Idle,
    Loading,
    Ready { document: Document, handle: BufferHandle, truncated: bool },
    Binary,
    Error(String),
}
