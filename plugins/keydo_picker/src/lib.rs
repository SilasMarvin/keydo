use std::any::Any;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering;
use std::time::Duration;

use keydo_core::context::ExecutionContext;
use keydo_core::dispatch::DispatchBus;
use keydo_core::event::KeydoEvent;
use keydo_core::plugin::PluginResult;
use keydo_core::plugin::context::PluginExecutionContext;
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

pub mod matcher;

pub use matcher::MatcherInjector;
pub use matcher::PickerEntry;
pub use matcher::PickerMatcher;
pub use matcher::PickerMatcherFactory;
pub use matcher::PickerSnapshot;
pub use matcher::impls::NoOpMatcher;
pub use matcher::impls::NoOpPickerWidget;
pub use matcher::impls::NucleoMatcher;
pub use matcher::impls::NucleoPickerWidget;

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

// ── Configuration ───────────────────────────────────────────────────────────

pub struct ColumnSpec {
    pub header: String,
    pub width: Constraint,
}

pub enum PreviewSource {
    None,
    Custom(Box<dyn Fn(&dyn Any) -> Vec<Line<'static>> + Send + Sync>),
}

pub struct PickerConfig {
    pub title: String,
    pub placeholder: String,
    pub columns: Vec<ColumnSpec>,
    pub preview: PreviewSource,
    pub debounce_ms: u64,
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
    inner: MatcherInjector<T>,
}

impl<T: PickerItem> PickerInjector<T> {
    pub fn push(&self, item: T) {
        self.inner.push(item);
    }
}

// ── PickerWidget ────────────────────────────────────────────────────────────

pub struct PickerWidget<M, T>
where
    T: PickerItem,
    M: PickerMatcher<T>,
{
    config: PickerConfig,
    input: InputLine,
    matcher: M,
    injector: PickerInjector<T>,
    selected: usize,
    on_accept: Option<AcceptCallback<T>>,
    on_cancel: Option<CancelCallback>,
    on_query_change: Option<QueryChangeCallback<T>>,
    dispatch: DispatchBus,
    debounce_gen: Arc<AtomicU64>,
    refresh_pending: Arc<AtomicBool>,
    pending_debounce_query: Arc<Mutex<Option<String>>>,
    last_handled_query: String,
    alive: Arc<AtomicBool>,
}

impl<T: PickerItem, M: PickerMatcher<T> + PickerMatcherFactory<T>> PickerWidget<M, T> {
    pub fn new(
        config: PickerConfig,
        on_accept: AcceptCallback<T>,
        on_cancel: Option<CancelCallback>,
        dispatch: DispatchBus,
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

        let widget = Self {
            config,
            input: InputLine::new().with_prefix("› "),
            matcher,
            injector: PickerInjector { inner: picker_injector.clone() },
            selected: 0,
            on_accept: Some(on_accept),
            on_cancel,
            on_query_change: None,
            dispatch,
            debounce_gen: Arc::new(AtomicU64::new(0)),
            refresh_pending,
            pending_debounce_query: Arc::new(Mutex::new(None)),
            last_handled_query: String::new(),
            alive,
        };

        (widget, PickerInjector { inner: picker_injector })
    }

    pub fn set_on_query_change(&mut self, cb: QueryChangeCallback<T>) {
        self.on_query_change = Some(cb);
    }

    /// Wire the `PickerRefresh` listener for this widget.
    /// Call this after `set_main_focus` returns the widget handle.
    pub fn register_refresh_listener(ctx: &mut PluginExecutionContext, handle: u64) {
        ctx.window().on::<PickerRefresh>().target_focus_raw::<Self>(handle).call(Self::on_refresh);
    }

    pub fn accept(
        &mut self,
        widget_id: WidgetId,
        _: &(),
        ctx: &mut InputContext<'_>,
    ) -> PluginResult {
        // Accept is intentionally a no-op when no item is selected (e.g., zero results).
        // The widget is still removed to close the picker.
        let query = self.input.text();
        if let Some(entry) = self.selected_entry() {
            if let Some(cb) = self.on_accept.as_ref() {
                cb(&entry.item, &query, widget_id, ctx)?;
            }
        }
        self.alive.store(false, Ordering::Release);
        ctx.window().remove_widget(widget_id);
        Ok(())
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

    pub fn on_refresh(&mut self, _: &(), _: &mut InputContext<'_>) -> PluginResult {
        self.refresh_pending.store(false, Ordering::Release);

        let pending = self.pending_debounce_query.lock().unwrap().take();
        if let Some(query) = pending {
            if query != self.last_handled_query {
                self.last_handled_query = query.clone();
                self.handle_query_change(query);
                return Ok(());
            }
        }

        self.matcher.tick(10);
        Ok(())
    }

    fn selected_entry(&self) -> Option<PickerEntry<T>> {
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
        // NOTE: restart() creates a new injector. Callers who stored a previous
        // injector handle (from a prior query change) will no longer receive items.
        // This is intentional — the on_query_change callback receives the fresh
        // injector that items should be pushed through for this query cycle.
        //
        // Nucleo's Injector is safe for concurrent pushes from any thread.
        // The callback below may push items from the debounce thread while nucleo reindexes.
        let new_injector = self.matcher.restart();
        self.injector = PickerInjector { inner: new_injector.clone() };
        self.selected = 0;

        if let Some(cb) = &self.on_query_change {
            let injector_clone = new_injector;
            cb(&query, &PickerInjector { inner: injector_clone });
            // NOTE: Items pushed via the callback are buffered in nucleo.
            // They will be indexed after the next render tick() call.
        }
    }
}

// ── Renderable ──────────────────────────────────────────────────────────────

impl<T: PickerItem, M: PickerMatcher<T> + PickerMatcherFactory<T>> Renderable
    for PickerWidget<M, T>
{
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
                &snapshot,
                self.selected,
                &self.config,
                outer[0],
                buf,
                ctx,
            );
            Self::render_preview(&self.config, &snapshot, self.selected, outer[1], buf, ctx);
        } else {
            Self::render_input_and_list(
                &mut self.input,
                &snapshot,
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

impl<T: PickerItem, M: PickerMatcher<T> + PickerMatcherFactory<T>> PickerWidget<M, T> {
    fn render_input_and_list(
        input: &mut InputLine,
        snapshot: &PickerSnapshot<T>,
        selected: usize,
        config: &PickerConfig,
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
        let list_area = list_block.inner(layout[1]);
        list_block.render(layout[1], buf);

        let count = snapshot.matched_item_count();
        let items: Vec<ListItem> = (0..count)
            .filter_map(|i| snapshot.get_item(i))
            .map(|entry| {
                let row = entry.item.render_row();
                let display = if row.cells.is_empty() {
                    entry.item.filter_text()
                } else {
                    row.cells.join("  ")
                };
                ListItem::new(display)
            })
            .collect();

        let mut state = ListState::default();
        if !items.is_empty() {
            let idx = selected.min(items.len().saturating_sub(1));
            state.select(Some(idx));
        }
        let list = List::new(items).highlight_style(Style::default().reversed());
        StatefulWidget::render(list, list_area, buf, &mut state);
    }

    fn render_preview(
        config: &PickerConfig,
        snapshot: &PickerSnapshot<T>,
        selected: usize,
        area: Rect,
        buf: &mut Buffer,
        _ctx: &RenderContext,
    ) {
        let preview_block = Block::default().borders(Borders::ALL).title("Preview");
        let preview_area = preview_block.inner(area);
        preview_block.render(area, buf);

        let count = snapshot.matched_item_count();
        let idx = if count == 0 { None } else { Some(selected.min(count.saturating_sub(1))) };
        let item = idx.and_then(|i| snapshot.get_item(i));
        match item {
            Some(entry) => match &config.preview {
                PreviewSource::Custom(f) => {
                    let lines = f(entry.item.as_any());
                    Paragraph::new(lines).render(preview_area, buf);
                }
                PreviewSource::None => {}
            },
            None => {
                Paragraph::new("No selection.").render(preview_area, buf);
            }
        }
    }
}

// ── Focusable ───────────────────────────────────────────────────────────────

impl<T: PickerItem, M: PickerMatcher<T> + PickerMatcherFactory<T>> Focusable
    for PickerWidget<M, T>
{
    fn cursor(&self, area: Rect, ctx: &RenderContext) -> Option<Cursor> {
        let has_preview = !matches!(self.config.preview, PreviewSource::None);
        let input_area = if has_preview {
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
        };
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
                    *pending.lock().unwrap() = Some(query);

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
