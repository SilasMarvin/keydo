use std::any::Any;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering;
use std::sync::mpsc::Receiver;
use std::sync::mpsc::Sender;
use std::time::Duration;

use keydo_core::buffer::core::Buffer as BufferCore;
use keydo_core::buffer::core::BufferBuilderError;
use keydo_core::buffer::store::BufferHandle;
use keydo_core::buffer::tags;
use keydo_core::context::ExecutionContext;
use keydo_core::dispatch::DispatchBus;
use keydo_core::event::KeydoEvent;
use keydo_core::plugin::PluginResult;
use keydo_core::plugin::deps::ratatui::buffer::Buffer;
use keydo_core::plugin::deps::ratatui::layout::Constraint;
use keydo_core::plugin::deps::ratatui::layout::Direction;
use keydo_core::plugin::deps::ratatui::layout::Layout;
use keydo_core::plugin::deps::ratatui::layout::Rect;
use keydo_core::plugin::deps::ratatui::style::Style;
use keydo_core::plugin::deps::ratatui::text::Line;
use keydo_core::plugin::deps::ratatui::widgets::Block;
use keydo_core::plugin::deps::ratatui::widgets::Borders;
use keydo_core::plugin::deps::ratatui::widgets::List;
use keydo_core::plugin::deps::ratatui::widgets::ListItem;
use keydo_core::plugin::deps::ratatui::widgets::ListState;
use keydo_core::plugin::deps::ratatui::widgets::Paragraph;
use keydo_core::plugin::deps::ratatui::widgets::StatefulWidget;
use keydo_core::plugin::deps::ratatui::widgets::Widget;
use keydo_core::runtime::GlobalRuntime;
use keydo_core::term::InputResult;
use keydo_core::term::TerminalInput;
use keydo_core::tui::widget::Focusable;
use keydo_core::tui::widget::InputContext;
use keydo_core::tui::widget::RenderContext;
use keydo_core::tui::widget::Renderable;
use keydo_core::tui::widget::WidgetId;
use keydo_core::tui::widget::cursor::Cursor;
use keydo_core::tui::widget::document::Document;
use keydo_core::tui::widget::input_line::InputLine;
use keydo_core::window::WindowOps;
use parking_lot::Mutex;

pub mod matcher;

pub use matcher::MatcherInjector;
pub use matcher::NoOpMatcher;
pub use matcher::NucleoMatcher;
pub use matcher::PickerMatcher;
pub use matcher::PickerSnapshot;

// ── Constants ───────────────────────────────────────────────────────────────

const PREVIEW_MAX_BYTES: usize = 256 * 1024;
const PREVIEW_MAX_LINES: usize = 400;

// ── PickerRefresh event ─────────────────────────────────────────────────────

pub struct PickerRefresh;
impl KeydoEvent for PickerRefresh {
    type Payload = ();
}

// ── PickerItem trait ────────────────────────────────────────────────────────

/// Anything that can appear in a picker list.
pub trait PickerItem: Any + Send + Sync + 'static {
    fn filter_text(&self) -> String;
    fn render_row(&self) -> PickerRow;
    fn as_any(&self) -> &dyn Any;
}

// ── PickerRow builder ───────────────────────────────────────────────────────

#[derive(Default)]
pub struct PickerRow {
    cells: Vec<String>,
}

impl PickerRow {
    pub fn new() -> Self {
        Self { cells: Vec::new() }
    }

    pub fn cell(mut self, text: impl Into<String>) -> Self {
        self.cells.push(text.into());
        self
    }
}

// ── File Preview Types ───────────────────────────────────────────────────────

/// Target for file preview rendering.
pub struct FilePreviewTarget {
    pub path: PathBuf,
    pub center_line: Option<u64>,
}

/// Type alias for extracting a file preview target from a picker item.
pub type PreviewPathExtractor<T> = Arc<dyn Fn(&T) -> Option<FilePreviewTarget> + Send + Sync>;

// ── Configuration ───────────────────────────────────────────────────────────

pub struct ColumnSpec {
    pub header: String,
    pub width: Constraint,
}

pub enum PreviewSource<T: PickerItem> {
    None,
    FilePreview { extractor: PreviewPathExtractor<T> },
    Custom(Box<dyn Fn(&dyn Any) -> Vec<Line<'static>> + Send + Sync>),
}

pub struct PickerConfig<T: PickerItem> {
    pub title: String,
    pub placeholder: String,
    pub columns: Vec<ColumnSpec>,
    pub preview: PreviewSource<T>,
    pub debounce_ms: u64,
    pub recreate_injector_on_query_change: bool,
}

// ── Callback types ──────────────────────────────────────────────────────────

pub type AcceptCallback<T> =
    Box<dyn Fn(&T, &str, WidgetId, &mut InputContext<'_>) -> PluginResult + Send + Sync>;
pub type CancelCallback =
    Box<dyn Fn(WidgetId, &mut InputContext<'_>) -> PluginResult + Send + Sync>;
pub type QueryChangeCallback<T> = Arc<dyn Fn(&str, &PickerInjector<T>) + Send + Sync>;

// ── PickerInjector ──────────────────────────────────────────────────────────

/// Push items into the picker from any thread.
/// Clone is cheap — all clones share the same underlying matcher injector.
#[derive(Clone)]
pub struct PickerInjector<T: PickerItem> {
    inner: Arc<dyn MatcherInjector<T>>,
}

impl<T: PickerItem> PickerInjector<T> {
    pub fn push(&self, item: T) {
        self.inner.push(item);
    }
}

// ── Preview state ───────────────────────────────────────────────────────────

enum PreviewState {
    Idle,
    Loading,
    Ready { document: Document, handle: BufferHandle, truncated: bool },
    Binary,
    Error(String),
}

struct PreviewResult {
    generation: u64,
    buffer: Option<BufferCore>,
    truncated: bool,
    binary: bool,
    error: Option<String>,
}

impl PreviewResult {
    fn error(generation: u64, message: String) -> Self {
        Self { generation, buffer: None, truncated: false, binary: false, error: Some(message) }
    }
}

struct PreviewShared {
    current_generation: u64,
    latest: Option<PreviewResult>,
}

impl PreviewShared {
    fn new() -> Self {
        Self { current_generation: 0, latest: None }
    }
}

struct PreviewRequest {
    path: PathBuf,
    center_line: Option<u64>,
    generation: u64,
}

struct PreviewWorker {
    tx: Sender<PreviewRequest>,
    generation: Arc<AtomicU64>,
    shared: Arc<Mutex<PreviewShared>>,
}

impl PreviewWorker {
    fn new(dispatch: DispatchBus, runtime: Arc<GlobalRuntime>) -> Self {
        let (tx, rx) = std::sync::mpsc::channel();
        let generation = Arc::new(AtomicU64::new(0));
        let shared = Arc::new(Mutex::new(PreviewShared::new()));
        let generation_for_worker = Arc::clone(&generation);
        let shared_for_worker = Arc::clone(&shared);
        let runtime_for_worker = Arc::clone(&runtime);
        std::thread::Builder::new()
            .name("keydo.picker-preview".into())
            .spawn(move || {
                preview_worker_loop(
                    rx,
                    dispatch,
                    generation_for_worker,
                    shared_for_worker,
                    runtime_for_worker,
                );
            })
            .expect("failed to spawn preview worker");

        Self { tx, generation, shared }
    }

    fn next_generation(&self) -> u64 {
        let next = self.generation.fetch_add(1, Ordering::Relaxed).wrapping_add(1);
        let mut shared = self.shared.lock();
        shared.current_generation = next;
        shared.latest = None;
        next
    }

    fn request_preview(&self, path: PathBuf, center_line: Option<u64>, generation: u64) {
        let _ = self.tx.send(PreviewRequest { path, center_line, generation });
    }

    fn take_latest(&self) -> Option<PreviewResult> {
        let mut shared = self.shared.lock();
        shared.latest.take()
    }
}

fn preview_worker_loop(
    rx: Receiver<PreviewRequest>,
    dispatch: DispatchBus,
    generation: Arc<AtomicU64>,
    shared: Arc<Mutex<PreviewShared>>,
    runtime: Arc<GlobalRuntime>,
) {
    loop {
        let mut request = match rx.recv() {
            Ok(request) => request,
            Err(_) => break,
        };

        // Skip stale requests
        while let Ok(next) = rx.try_recv() {
            request = next;
        }

        if generation.load(Ordering::Relaxed) != request.generation {
            continue;
        }

        let result = load_preview(&request.path, request.generation, &generation, runtime.as_ref());
        let Some(result) = result else {
            continue;
        };

        if generation.load(Ordering::Relaxed) != result.generation {
            continue;
        }

        let mut shared = shared.lock();
        if result.generation != shared.current_generation {
            continue;
        }
        shared.latest = Some(result);
        drop(shared);
        dispatch.dispatch_event::<PickerRefresh>(());
    }
}

fn load_preview(
    path: &PathBuf,
    generation: u64,
    generation_token: &AtomicU64,
    runtime: &GlobalRuntime,
) -> Option<PreviewResult> {
    if generation_token.load(Ordering::Relaxed) != generation {
        return None;
    }

    let line_range = 0..PREVIEW_MAX_LINES;
    let buffer = match BufferCore::builder()
        .with_loader(runtime.syntax_loader())
        .with_tag(tags::PREVIEW)
        .from_file(path.clone())
        .with_line_range(line_range)
        .with_max_bytes(PREVIEW_MAX_BYTES)
        .build()
    {
        Ok(buffer) => buffer,
        Err(BufferBuilderError::BinaryFile { .. }) => {
            return Some(PreviewResult {
                generation,
                buffer: None,
                truncated: false,
                binary: true,
                error: None,
            });
        }
        Err(err) => {
            return Some(PreviewResult::error(generation, format!("Failed to read file: {err}")));
        }
    };

    let truncated: bool = match &buffer.source {
        keydo_core::buffer::core::BufferSource::File {
            load: keydo_core::buffer::core::FileLoad::Partial { truncated, .. },
            ..
        } => *truncated,
        _ => false,
    };

    Some(PreviewResult { generation, buffer: Some(buffer), truncated, binary: false, error: None })
}

// ── PickerWidget ────────────────────────────────────────────────────────────

pub struct PickerWidget<M, T>
where
    T: PickerItem,
    M: PickerMatcher<T>,
{
    config: PickerConfig<T>,
    input: InputLine,
    matcher: M,
    injector: PickerInjector<T>,
    selected: usize,
    on_cancel: Option<CancelCallback>,
    on_query_change: Option<QueryChangeCallback<T>>,
    dispatch: DispatchBus,
    debounce_gen: Arc<AtomicU64>,
    refresh_pending: Arc<AtomicBool>,
    pending_debounce_query: Arc<Mutex<Option<String>>>,
    last_handled_query: String,
    alive: Arc<AtomicBool>,
    // Preview state
    preview_target: Option<PathBuf>,
    preview_state: PreviewState,
    preview_worker: Option<PreviewWorker>,
}

impl<T: PickerItem, M: PickerMatcher<T>> PickerWidget<M, T> {
    pub fn new(
        config: PickerConfig<T>,
        on_cancel: Option<CancelCallback>,
        on_query_change: Option<QueryChangeCallback<T>>,
        dispatch: DispatchBus,
        runtime: Arc<GlobalRuntime>,
    ) -> (Self, PickerInjector<T>) {
        let refresh_pending = Arc::new(AtomicBool::new(false));

        let notify = {
            let refresh_pending = Arc::clone(&refresh_pending);
            let dispatch = dispatch.clone();
            Arc::new(move || {
                if !refresh_pending.swap(true, Ordering::AcqRel) {
                    dispatch.dispatch_event::<PickerRefresh>(());
                }
            })
        };

        let matcher = M::new(notify);
        let injector = matcher.injector();
        let picker_injector = injector.clone();

        let alive = Arc::new(AtomicBool::new(true));

        // Initialize preview worker if needed
        let preview_worker = match &config.preview {
            PreviewSource::FilePreview { .. } => {
                Some(PreviewWorker::new(dispatch.clone(), Arc::clone(&runtime)))
            }
            _ => None,
        };

        let widget = Self {
            config,
            input: InputLine::new().with_prefix("› "),
            matcher,
            injector: PickerInjector { inner: picker_injector.clone() },
            selected: 0,
            on_cancel,
            on_query_change,
            dispatch,
            debounce_gen: Arc::new(AtomicU64::new(0)),
            refresh_pending,
            pending_debounce_query: Arc::new(Mutex::new(None)),
            last_handled_query: String::new(),
            alive,
            preview_target: None,
            preview_state: PreviewState::Idle,
            preview_worker,
        };

        (widget, PickerInjector { inner: picker_injector })
    }

    /// Marks the widget as closed. Idempotent.
    pub fn close(&self) {
        self.alive.store(false, Ordering::Release);
    }

    pub fn cancel(
        &mut self,
        widget_id: WidgetId,
        _: &(),
        ctx: &mut InputContext<'_>,
    ) -> PluginResult {
        if let Some(cb) = self.on_cancel.take() {
            cb(widget_id, ctx)?;
        }
        self.alive.store(false, Ordering::Release);
        ctx.window().remove_widget(widget_id);
        Ok(())
    }

    pub fn select_next(&mut self, _: WidgetId, _: &(), _: &mut InputContext<'_>) -> PluginResult {
        let max = self.matcher.snapshot().matched_item_count();
        if max == 0 {
            return Ok(());
        }
        self.selected = (self.selected + 1).min(max.saturating_sub(1));
        Ok(())
    }

    pub fn select_prev(&mut self, _: WidgetId, _: &(), _: &mut InputContext<'_>) -> PluginResult {
        if self.selected > 0 {
            self.selected -= 1;
        }
        Ok(())
    }

    pub fn on_refresh(&mut self, _: &(), ctx: &mut InputContext<'_>) -> PluginResult {
        self.refresh_pending.store(false, Ordering::Release);

        let pending = self.pending_debounce_query.lock().take();
        if let Some(query) = pending {
            if query != self.last_handled_query {
                self.last_handled_query = query.clone();
                self.handle_query_change(query);
                return Ok(());
            }
        }

        self.matcher.tick(10);
        self.update_preview(ctx);
        Ok(())
    }

    pub fn selected_item(&self) -> Option<T> {
        let snapshot = self.matcher.snapshot();
        let count = snapshot.matched_item_count();
        if count == 0 {
            return None;
        }
        snapshot.get_item(self.selected.min(count.saturating_sub(1)))
    }

    fn update_query(&mut self) {
        let query = self.input.text();
        self.matcher.set_query(&query);
    }

    fn handle_query_change(&mut self, query: String) {
        let injector = if self.config.recreate_injector_on_query_change {
            let new_injector = self.matcher.restart();
            self.injector = PickerInjector { inner: new_injector.clone() };
            new_injector
        } else {
            self.injector.inner.clone()
        };

        self.selected = 0;

        if let Some(cb) = &self.on_query_change {
            cb(&query, &PickerInjector { inner: injector });
        }
    }

    fn update_preview(&mut self, ctx: &mut InputContext<'_>) {
        let extractor = match &self.config.preview {
            PreviewSource::FilePreview { extractor } => extractor,
            _ => return,
        };

        let selected = self.selected_item();
        let next_target =
            selected.as_ref().and_then(|item| extractor(item).map(|t| t.path.clone()));

        if self.preview_target == next_target {
            return;
        }

        self.preview_target = next_target.clone();
        let generation = self.preview_worker.as_ref().map(|w| w.next_generation()).unwrap_or(0);

        if let Some(path) = next_target {
            self.preview_state = PreviewState::Loading;
            if let Some(worker) = &self.preview_worker {
                worker.request_preview(path, None, generation);
            }
        } else {
            self.preview_state = PreviewState::Idle;
        }

        self.apply_preview_updates(ctx);
    }

    fn apply_preview_updates(&mut self, ctx: &mut InputContext<'_>) {
        let Some(worker) = &self.preview_worker else {
            return;
        };

        let result = worker.take_latest();
        let Some(result) = result else {
            return;
        };

        if let Some(message) = result.error {
            self.preview_state = PreviewState::Error(message);
            return;
        }

        if result.binary {
            self.preview_state = PreviewState::Binary;
            return;
        }

        let Some(buffer) = result.buffer else {
            self.preview_state = PreviewState::Error("Preview unavailable.".to_string());
            return;
        };

        let handle = match keydo_core::context::insert_buffer(ctx, buffer, false) {
            Ok(handle) => handle,
            Err(e) => {
                self.preview_state = PreviewState::Error(format!("Failed to insert buffer: {e}"));
                return;
            }
        };

        let buffer_id = handle.id();
        let buffer_arc = ctx.buffers().get(buffer_id).expect("preview buffer inserted");
        let document = Document::new(buffer_arc);
        self.preview_state = PreviewState::Ready { document, handle, truncated: result.truncated };
    }
}

// ── Renderable ──────────────────────────────────────────────────────────────

impl<T: PickerItem, M: PickerMatcher<T>> Renderable for PickerWidget<M, T> {
    fn render(&mut self, area: Rect, buf: &mut Buffer, ctx: &RenderContext) {
        self.matcher.tick(10);
        let snapshot = self.matcher.snapshot();

        let has_preview = !matches!(self.config.preview, PreviewSource::None);

        if has_preview {
            let outer = Layout::default()
                .direction(Direction::Horizontal)
                .constraints([Constraint::Percentage(55), Constraint::Percentage(45)])
                .split(area);
            Self::render_input_and_list(
                &mut self.input,
                &*snapshot,
                self.selected,
                &self.config,
                outer[0],
                buf,
                ctx,
            );
            Self::render_preview(&mut self.preview_state, outer[1], buf, ctx);
        } else {
            Self::render_input_and_list(
                &mut self.input,
                &*snapshot,
                self.selected,
                &self.config,
                area,
                buf,
                ctx,
            );
        }
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

impl<T: PickerItem, M: PickerMatcher<T>> PickerWidget<M, T> {
    fn input_area(area: Rect, has_preview: bool) -> Rect {
        if has_preview {
            let outer = Layout::default()
                .direction(Direction::Horizontal)
                .constraints([Constraint::Percentage(55), Constraint::Percentage(45)])
                .split(area);
            let left = Layout::default()
                .direction(Direction::Vertical)
                .constraints([Constraint::Length(1), Constraint::Min(1)])
                .split(outer[0]);
            left[0]
        } else {
            let layout = Layout::default()
                .direction(Direction::Vertical)
                .constraints([Constraint::Length(1), Constraint::Min(1)])
                .split(area);
            layout[0]
        }
    }

    fn render_input_and_list(
        input: &mut InputLine,
        snapshot: &dyn PickerSnapshot<T>,
        selected: usize,
        config: &PickerConfig<T>,
        area: Rect,
        buf: &mut Buffer,
        ctx: &RenderContext,
    ) {
        let layout = Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Length(1), Constraint::Min(1)])
            .split(area);

        input.render(layout[0], buf, ctx);
        buf.set_style(layout[0], ctx.runtime().theme().get("ui.text.focus"));

        let list_block = Block::default().borders(Borders::ALL).title(config.title.as_str());
        let list_inner = list_block.inner(layout[1]);
        list_block.render(layout[1], buf);

        // Virtualize: only render visible window centered around selected item
        let list_height = list_inner.height as usize;
        let total = snapshot.matched_item_count();

        // Center selection in visible area
        let half_height = list_height / 2;
        let start = selected.saturating_sub(half_height);
        let end = (start + list_height).min(total);
        // Adjust start if end was clamped
        let start = end.saturating_sub(list_height).max(0);

        let items: Vec<ListItem> = (start..end)
            .filter_map(|i| snapshot.get_item(i))
            .map(|entry| {
                let row = entry.render_row();
                let display =
                    if row.cells.is_empty() { entry.filter_text() } else { row.cells.join("  ") };
                ListItem::new(display)
            })
            .collect();

        let mut state = ListState::default();
        if total > 0 {
            state.select(Some(selected.saturating_sub(start)));
        }
        let list = List::new(items).highlight_style(Style::default().reversed());
        StatefulWidget::render(list, list_inner, buf, &mut state);
    }

    fn render_preview(
        preview_state: &mut PreviewState,
        area: Rect,
        buf: &mut Buffer,
        ctx: &RenderContext,
    ) {
        let preview_block = Block::default().borders(Borders::ALL).title("Preview");
        let preview_area = preview_block.inner(area);
        preview_block.render(area, buf);

        match preview_state {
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
            PreviewState::Ready { document, truncated, .. } => {
                let mut title = "Preview".to_string();
                if *truncated {
                    title.push_str(" (truncated)");
                }
                let title_block = Block::default().title(title).borders(Borders::BOTTOM);
                let title_area = Rect::new(area.x, area.y, area.width, 1);
                title_block.render(title_area, buf);
                document.render_with_context(preview_area, buf, ctx);
            }
        }
    }
}

// ── Focusable ───────────────────────────────────────────────────────────────

impl<T: PickerItem, M: PickerMatcher<T>> Focusable for PickerWidget<M, T> {
    fn cursor(&self, area: Rect, ctx: &RenderContext) -> Option<Cursor> {
        let has_preview = !matches!(self.config.preview, PreviewSource::None);
        let input_area = Self::input_area(area, has_preview);
        self.input.cursor(input_area, ctx)
    }

    fn handle_input(&mut self, input: &TerminalInput, ctx: &mut InputContext) -> InputResult {
        if let InputResult::Handled = self.input.handle_input(input, ctx) {
            self.update_query();
            self.selected = 0;

            if self.on_query_change.is_some() {
                let generation = self.debounce_gen.fetch_add(1, Ordering::Relaxed) + 1;
                let query = self.input.text();
                let debounce_ms = self.config.debounce_ms;
                let debounce_gen = Arc::clone(&self.debounce_gen);
                let pending = Arc::clone(&self.pending_debounce_query);
                let dispatch = self.dispatch.clone();
                let alive = Arc::clone(&self.alive);

                if debounce_ms == 0 {
                    self.handle_query_change(query);
                } else {
                    *pending.lock() = Some(query);

                    std::thread::spawn(move || {
                        std::thread::sleep(Duration::from_millis(debounce_ms));
                        if !alive.load(Ordering::Relaxed) {
                            return;
                        }
                        if debounce_gen.load(Ordering::Relaxed) != generation {
                            return;
                        }
                        dispatch.dispatch_event::<PickerRefresh>(());
                    });
                }
            }

            return InputResult::Handled;
        }
        InputResult::NotHandled
    }
}
