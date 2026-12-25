//! Pickers for plugins to build on: a query line over a list of items, filtered as the query
//! changes, with an optional preview of the selected item.
//!
//! This crate is a library, not a plugin. A plugin defines a `Mode` whose widget is a
//! [`PickerWidget`], fills it through the [`PickerInjector`] that [`PickerWidget::new`] returns,
//! opens it with [`PickerWidget::open`] or [`PickerWidget::open_floating`], and registers its own
//! actions over methods such as [`PickerWidget::select_next`] and [`PickerWidget::cancel`].
//! [`NucleoMatcher`] matches fuzzily and [`NoOpMatcher`] lists every item in the order it arrives,
//! whatever the query. [`preview`] has previews of files and buffers. `keydo_file_search` is a
//! small complete example.

use std::any::Any;
use std::sync::Arc;
use std::sync::OnceLock;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;
use std::time::Duration;

use keydo_core::action::WidgetActionOutcome;
use keydo_core::context::Ctx;
use keydo_core::context::CtxMut;
use keydo_core::context::InWindow;
use keydo_core::context::Of;
use keydo_core::dispatch::DispatchBus;
use keydo_core::dispatch::Timer;
use keydo_core::event::Event;
use keydo_core::mode::Mode;
use keydo_core::plugin::deps::ratatui::buffer::Buffer;
use keydo_core::plugin::deps::ratatui::layout::Constraint;
use keydo_core::plugin::deps::ratatui::layout::Direction;
use keydo_core::plugin::deps::ratatui::layout::Layout;
use keydo_core::plugin::deps::ratatui::layout::Rect;
use keydo_core::plugin::deps::ratatui::text::Span;
use keydo_core::plugin::deps::ratatui::widgets::Block;
use keydo_core::plugin::deps::ratatui::widgets::Borders;
use keydo_core::plugin::deps::ratatui::widgets::List;
use keydo_core::plugin::deps::ratatui::widgets::ListItem;
use keydo_core::plugin::deps::ratatui::widgets::ListState;
use keydo_core::plugin::deps::ratatui::widgets::StatefulWidget;
use keydo_core::plugin::deps::ratatui::widgets::Widget;
use keydo_core::term::TerminalInput;
use keydo_core::theme::ui;
use keydo_core::tui::popup::PopupFrame;
use keydo_core::tui::widget::Floatable;
use keydo_core::tui::widget::Focus;
use keydo_core::tui::widget::Focusable;
use keydo_core::tui::widget::Renderable;
use keydo_core::tui::widget::WidgetId;
use keydo_core::tui::widget::cursor::Cursor;
use keydo_core::tui::widget::input_line::InputLine;
use keydo_core::window::handle::Handle;
use keydo_types::WindowId;
use unicode_width::UnicodeWidthChar;
use unicode_width::UnicodeWidthStr;

/// How long a handler waits for a match under way, so the frame after it shows the matches.
const MATCH_WAIT_MS: u64 = 10;

/// How long a match that outlasted the wait is left before the picker looks at it again.
const RUNNING_MATCH_RECHECK: Duration = Duration::from_millis(100);

mod matcher;
mod open;
pub mod preview;

pub use matcher::MatcherInjector;
pub use matcher::NoOpMatcher;
pub use matcher::NucleoMatcher;
pub use matcher::PickerMatcher;
pub use matcher::PickerSnapshot;
pub use open::OpenSelectionArgs;
pub use open::OpenTarget;

/// The pickers of the window it is sent to have something new to show.
pub(crate) struct PickerRefresh;

impl Event for PickerRefresh {
    type Payload = ();
    type Scope = InWindow;
}

/// A picker's query has stood for its debounce.
struct PickerQueryDue;

impl Event for PickerQueryDue {
    type Payload = QueryDue;
    type Scope = InWindow;
}

/// The picker, of those in the window it is sent to, whose query is due.
struct QueryDue {
    widget: WidgetId,
}

/// Refreshes a picker from any thread, from when the picker is shown in a window until it closes.
#[derive(Clone)]
pub struct PickerRefresher {
    dispatch: DispatchBus,
    window: Arc<OnceLock<WindowId>>,
    closed: Arc<AtomicBool>,
    /// The picker's own widget, once it is in its window.
    widget: Arc<OnceLock<WidgetId>>,
}

impl PickerRefresher {
    fn new(dispatch: DispatchBus) -> Self {
        let (window, closed) = (Arc::new(OnceLock::new()), Arc::new(AtomicBool::new(false)));
        Self { dispatch, window, closed, widget: Arc::new(OnceLock::new()) }
    }

    /// Asks the picker's window to refresh it. Before the picker is shown this does nothing,
    /// since showing it refreshes it, and nor does it once the picker has closed.
    pub fn refresh(&self) {
        if let Some(window) = self.window() {
            self.dispatch.dispatch_event_in::<PickerRefresh>(window, ());
        }
    }

    /// [`Self::refresh`] once `delay` has passed, unless the timer is dropped first.
    fn refresh_after(&self, delay: Duration) -> Option<Timer> {
        let window = self.window()?;
        Some(self.dispatch.dispatch_event_in_after::<PickerRefresh>(window, delay, ()))
    }

    /// Tells the picker its query is due once `delay` has passed, unless the timer is dropped
    /// first.
    fn query_due_after(&self, delay: Duration) -> Option<Timer> {
        let (window, widget) = (self.window()?, *self.widget.get()?);
        Some(self.dispatch.dispatch_event_in_after::<PickerQueryDue>(
            window,
            delay,
            QueryDue { widget },
        ))
    }

    /// The window the picker is shown in, while it is open.
    fn window(&self) -> Option<WindowId> {
        if self.closed.load(Ordering::Acquire) {
            return None;
        }
        self.window.get().copied()
    }

    fn shown_in(&self, window: WindowId) {
        self.window.set(window).ok();
        self.refresh();
    }

    fn mounted_as(&self, widget: WidgetId) {
        self.widget.set(widget).ok();
    }

    fn close(&self) {
        self.closed.store(true, Ordering::Release);
    }
}

/// Anything that can appear in a picker list.
pub trait PickerItem: Eq + Clone + PartialEq + Any + Send + Sync + 'static {
    fn filter_text(&self) -> String;
    fn render_row(&self) -> PickerRow;
    fn as_any(&self) -> &dyn Any;
}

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

/// Which end of an over-long cell to cut when it doesn't fit its column.
#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum CellTruncate {
    /// Drop the tail, append `…`. Good for free-form text.
    #[default]
    End,
    /// Drop the head, prepend `…`. Good for paths so the file name stays visible.
    Start,
}

pub struct ColumnSpec {
    pub header: String,
    pub width: Constraint,
    pub truncate: CellTruncate,
}

impl ColumnSpec {
    pub fn new(header: impl Into<String>, width: Constraint) -> Self {
        Self { header: header.into(), width, truncate: CellTruncate::End }
    }

    /// Truncate this column from the start (keep the end visible) — useful for paths.
    pub fn truncate_start(mut self) -> Self {
        self.truncate = CellTruncate::Start;
        self
    }
}

/// Resolve the column constraints into concrete cell widths that sum to `total_width`,
/// so every row lines up regardless of cell contents. Returns an empty vec when there are
/// no columns (callers fall back to a plain join).
fn resolve_column_widths(columns: &[ColumnSpec], total_width: u16) -> Vec<u16> {
    if columns.is_empty() || total_width == 0 {
        return Vec::new();
    }
    let constraints: Vec<Constraint> = columns.iter().map(|c| c.width).collect();
    Layout::horizontal(constraints)
        .split(Rect::new(0, 0, total_width, 1))
        .iter()
        .map(|rect| rect.width)
        .collect()
}

/// Lay a row's cells into fixed-width columns, truncating (with `…`) and padding each cell so
/// the columns align. All but the last column reserve one trailing space as a gutter.
fn format_row(cells: &[String], columns: &[ColumnSpec], widths: &[u16]) -> String {
    let mut out = String::new();
    let last = widths.len().saturating_sub(1);
    for (idx, &width) in widths.iter().enumerate() {
        let width = width as usize;
        if width == 0 {
            continue;
        }
        let cell = cells.get(idx).map(String::as_str).unwrap_or("");
        let truncate = columns.get(idx).map(|c| c.truncate).unwrap_or_default();
        // Reserve a single-column gutter between columns (not after the last one).
        let content_width = if idx == last { width } else { width.saturating_sub(1) };
        let fitted = fit_cell(cell, content_width, truncate);
        let used = UnicodeWidthStr::width(fitted.as_str());
        out.push_str(&fitted);
        out.extend(std::iter::repeat_n(' ', width.saturating_sub(used)));
    }
    out
}

/// Truncate `s` to at most `max_width` display columns, inserting `…` at the cut. A cell that
/// already fits is returned unchanged.
fn fit_cell(s: &str, max_width: usize, truncate: CellTruncate) -> String {
    if UnicodeWidthStr::width(s) <= max_width {
        return s.to_string();
    }
    if max_width == 0 {
        return String::new();
    }
    if max_width == 1 {
        return "…".to_string();
    }
    let budget = max_width - 1; // leave room for the ellipsis
    match truncate {
        CellTruncate::End => {
            let mut width = 0;
            let mut out = String::new();
            for ch in s.chars() {
                let cw = UnicodeWidthChar::width(ch).unwrap_or(0);
                if width + cw > budget {
                    break;
                }
                width += cw;
                out.push(ch);
            }
            out.push('…');
            out
        }
        CellTruncate::Start => {
            let mut width = 0;
            let mut tail: Vec<char> = Vec::new();
            for ch in s.chars().rev() {
                let cw = UnicodeWidthChar::width(ch).unwrap_or(0);
                if width + cw > budget {
                    break;
                }
                width += cw;
                tail.push(ch);
            }
            let mut out = String::from("…");
            out.extend(tail.into_iter().rev());
            out
        }
    }
}

/// What a picker shows beside its list for the selected item: a part of the picker.
pub trait PreviewWidget<T: PickerItem>: Send + Sync + 'static {
    fn update_selected_item(&mut self, item: Option<T>, query: &str);

    /// Called once, as the picker is made. A preview that loads off the main loop keeps `refresh`
    /// and refreshes the picker with it when a load finishes, which nothing else will.
    fn bind_refresher(&mut self, _refresh: PickerRefresher) {}

    /// Draws the preview into `area` as it stands. Reads only.
    fn render(&self, area: Rect, buf: &mut Buffer, ctx: Ctx<'_, InWindow>);

    /// Takes in what it loaded and saves what depends on `area`, where the preview is drawn.
    /// `None` when it is not shown.
    fn settle(&mut self, _area: Option<Rect>, _ctx: &mut CtxMut<'_, InWindow>) {}
}

/// What a picker's owner keeps in it, told each time the selection changes.
pub trait PickerState<T>: Send + Sync + 'static {
    fn selected(&mut self, _item: Option<&T>) {}
}

impl<T> PickerState<T> for () {}

pub enum PreviewSource<T: PickerItem> {
    None,
    Custom(Box<dyn PreviewWidget<T>>),
}

pub struct PickerConfig<T: PickerItem> {
    pub title: String,
    pub placeholder: String,
    pub columns: Vec<ColumnSpec>,
    pub preview: Option<Box<dyn PreviewWidget<T>>>,
    pub debounce_ms: u64,
    pub recreate_injector_on_query_change: bool,
}

pub type CancelCallback =
    Box<dyn Fn(WidgetId, &mut CtxMut<'_, InWindow>) -> anyhow::Result<()> + Send + Sync>;
pub type QueryChangeCallback<T> = Arc<dyn Fn(&str, &PickerInjector<T>) + Send + Sync>;
/// Where a floating picker goes in the window `ctx` reads, given the rows it would fill.
pub type PlaceCallback = Box<dyn Fn(Ctx<'_, InWindow>, u16) -> Rect + Send + Sync>;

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

// ── PickerWidget ────────────────────────────────────────────────────────────

pub struct PickerWidget<M, T, S = ()>
where
    T: PickerItem,
    M: PickerMatcher<T>,
    S: PickerState<T>,
{
    config: PickerConfig<T>,
    input: InputLine,
    matcher: M,
    injector: PickerInjector<T>,
    selected_index: usize,
    last_selected_item: Option<T>,
    on_cancel: Option<CancelCallback>,
    on_query_change: Option<QueryChangeCallback<T>>,
    refresh: PickerRefresher,
    /// Whether the matcher has asked for a refresh that has not run.
    refresh_pending: Arc<AtomicBool>,
    /// Refreshes again while the match is still running.
    recheck: Option<Timer>,
    /// Says the query has stood for the debounce; replaced by each edit.
    debounce: Option<Timer>,
    place: Option<PlaceCallback>,
    state: S,
}

impl<T: PickerItem, M: PickerMatcher<T>> PickerWidget<M, T> {
    pub fn new(
        config: PickerConfig<T>,
        on_cancel: Option<CancelCallback>,
        on_query_change: Option<QueryChangeCallback<T>>,
        dispatch: DispatchBus,
    ) -> (Self, PickerInjector<T>) {
        Self::with_state(config, on_cancel, on_query_change, dispatch, ())
    }
}

impl<T: PickerItem, M: PickerMatcher<T>, S: PickerState<T>> PickerWidget<M, T, S> {
    /// A picker holding `state`, which hears of each change of selection.
    pub fn with_state(
        mut config: PickerConfig<T>,
        on_cancel: Option<CancelCallback>,
        on_query_change: Option<QueryChangeCallback<T>>,
        dispatch: DispatchBus,
        state: S,
    ) -> (Self, PickerInjector<T>) {
        let refresh = PickerRefresher::new(dispatch);
        let refresh_pending = Arc::new(AtomicBool::new(false));
        if let Some(preview) = &mut config.preview {
            preview.bind_refresher(refresh.clone());
        }

        let notify = {
            let (refresh_pending, refresh) = (Arc::clone(&refresh_pending), refresh.clone());
            Arc::new(move || {
                if !refresh_pending.swap(true, Ordering::AcqRel) {
                    refresh.refresh();
                }
            })
        };

        let matcher = M::new(notify);
        let injector = matcher.injector();
        let picker_injector = injector.clone();

        let widget = Self {
            config,
            input: InputLine::new().with_prefix("› "),
            matcher,
            injector: PickerInjector { inner: picker_injector.clone() },
            selected_index: 0,
            last_selected_item: None,
            on_cancel,
            on_query_change,
            refresh,
            refresh_pending,
            recheck: None,
            debounce: None,
            place: None,
            state,
        };

        (widget, PickerInjector { inner: picker_injector })
    }

    /// Shows the picker as `window`'s main widget, focused and hearing its matcher.
    pub fn open<D: Mode<Widget = Self>>(self, ctx: &mut CtxMut<'_, InWindow>) -> Handle<Self> {
        let refresh = self.refresh.clone();
        refresh.shown_in(ctx.window_id());
        let handle = ctx.set_main::<D>(self);
        refresh.mounted_as(handle.id());
        Self::listen(ctx, handle)
    }

    /// [`Self::open`], floating at `z_index`.
    pub fn open_floating<D: Mode<Widget = Self>>(
        self,
        ctx: &mut CtxMut<'_, InWindow>,
        z_index: u8,
    ) -> Handle<Self> {
        let refresh = self.refresh.clone();
        refresh.shown_in(ctx.window_id());
        let handle = ctx.add_floating_focus::<D>(self, z_index);
        refresh.mounted_as(handle.id());
        Self::listen(ctx, handle)
    }

    fn listen(ctx: &mut CtxMut<'_, InWindow>, handle: Handle<Self>) -> Handle<Self> {
        ctx.on::<PickerRefresh>()
            .target(handle)
            .call(|picker, refresh, _| picker.on_refresh(refresh));
        ctx.on::<PickerQueryDue>().target(handle).call(|picker, due, _| picker.on_query_due(due));
        ctx.set_focus(handle);
        handle
    }

    /// Where the picker goes when it floats in a window, drawn in a [`PopupFrame`]; the whole
    /// window, unframed, unless set.
    pub fn set_placement(&mut self, place: PlaceCallback) {
        self.place = Some(place);
    }

    pub fn state(&self) -> &S {
        &self.state
    }

    pub fn state_mut(&mut self) -> &mut S {
        &mut self.state
    }

    /// Stops the picker asking to be refreshed. Idempotent.
    pub fn close(&self) {
        self.refresh.close();
    }

    pub fn cancel(
        &mut self,
        _: &(),
        ctx: &mut CtxMut<'_, Of<Self>>,
    ) -> anyhow::Result<WidgetActionOutcome<Self>> {
        if let Some(cb) = self.on_cancel.take() {
            cb(ctx.handle().id(), &mut ctx.in_window_mut())?;
        }
        self.refresh.close();
        ctx.remove();
        Ok(WidgetActionOutcome::done())
    }

    pub fn select_next(
        &mut self,
        _: &(),
        _: &mut CtxMut<'_, Of<Self>>,
    ) -> anyhow::Result<WidgetActionOutcome<Self>> {
        let max = self.matcher.snapshot().matched_item_count();
        if max == 0 {
            return Ok(WidgetActionOutcome::done());
        }
        self.selected_index = (self.selected_index + 1).min(max.saturating_sub(1));
        self.update_preview();
        Ok(WidgetActionOutcome::done())
    }

    pub fn select_prev(
        &mut self,
        _: &(),
        _: &mut CtxMut<'_, Of<Self>>,
    ) -> anyhow::Result<WidgetActionOutcome<Self>> {
        if self.selected_index > 0 {
            self.selected_index -= 1;
        }
        self.update_preview();
        Ok(WidgetActionOutcome::done())
    }

    fn on_refresh(&mut self, _: &()) -> anyhow::Result<()> {
        self.refresh_pending.store(false, Ordering::Release);
        let running = self.matcher.tick(MATCH_WAIT_MS);
        // The matcher's own word that a match has finished can be lost.
        self.recheck =
            if running { self.refresh.refresh_after(RUNNING_MATCH_RECHECK) } else { None };
        self.update_preview();
        Ok(())
    }

    /// Hands the query over once it has stood for the debounce; an edit since cancels the timer.
    fn on_query_due(&mut self, due: &QueryDue) -> anyhow::Result<()> {
        if self.refresh.widget.get() != Some(&due.widget) || self.refresh.window().is_none() {
            return Ok(());
        }
        self.debounce = None;
        self.hand_over(&self.input.text());
        Ok(())
    }

    /// Replaces every item, keeping selected the item with the same `key`, or else the same row.
    pub fn replace_items<K: PartialEq>(
        &mut self,
        items: impl IntoIterator<Item = T>,
        key: impl Fn(&T) -> K,
    ) {
        let selected = self.selected_item().map(|item| key(&item));
        self.injector = PickerInjector { inner: self.matcher.restart() };
        for item in items {
            self.injector.push(item);
        }
        // Matched now, so no frame or action sees the list empty.
        self.matcher.tick(MATCH_WAIT_MS);
        let snapshot = self.matcher.snapshot();
        let count = snapshot.matched_item_count();
        let found = selected.and_then(|selected| {
            (0..count).find(|&i| snapshot.get_item(i).is_some_and(|item| key(&item) == selected))
        });
        self.selected_index = found.unwrap_or(self.selected_index.min(count.saturating_sub(1)));
        drop(snapshot);
        self.refresh.refresh();
    }

    /// Selects the first matched item `matches` accepts, leaving the selection alone if none does.
    pub fn select(&mut self, matches: impl Fn(&T) -> bool) {
        let snapshot = self.matcher.snapshot();
        let count = snapshot.matched_item_count();
        let found = (0..count).find(|&i| snapshot.get_item(i).is_some_and(|item| matches(&item)));
        drop(snapshot);
        if let Some(index) = found {
            self.selected_index = index;
            self.refresh.refresh();
        }
    }

    pub fn selected_item(&self) -> Option<T> {
        let snapshot = self.matcher.snapshot();
        let count = snapshot.matched_item_count();
        if count == 0 {
            return None;
        }
        snapshot.get_item(self.selected_index.min(count.saturating_sub(1)))
    }

    /// Matches against the text now in the input. A picker that asks its owner for each query
    /// drops what the last one listed at once, and asks once this one has stood for the debounce.
    fn query_edited(&mut self) {
        let query = self.input.text();
        self.matcher.set_query(&query);
        self.selected_index = 0;
        self.refresh.refresh();
        if self.on_query_change.is_none() {
            return;
        }
        if self.config.recreate_injector_on_query_change {
            self.injector = PickerInjector { inner: self.matcher.restart() };
        }
        if self.config.debounce_ms == 0 {
            self.hand_over(&query);
            return;
        }
        let debounce = Duration::from_millis(self.config.debounce_ms);
        self.debounce = self.refresh.query_due_after(debounce);
    }

    /// Asks the picker's owner for what `query` lists.
    fn hand_over(&self, query: &str) {
        if let Some(on_query_change) = &self.on_query_change {
            on_query_change(query, &self.injector);
        }
    }

    fn update_preview(&mut self) {
        let selected = self.selected_item();
        if selected != self.last_selected_item {
            self.state.selected(selected.as_ref());
            if let Some(widget) = &mut self.config.preview {
                widget.update_selected_item(selected.clone(), &self.input.text());
            }
            self.last_selected_item = selected;
        }
    }
}

impl<M, T, S> Drop for PickerWidget<M, T, S>
where
    T: PickerItem,
    M: PickerMatcher<T>,
    S: PickerState<T>,
{
    fn drop(&mut self) {
        self.refresh.close();
    }
}

impl<T: PickerItem, M: PickerMatcher<T>, S: PickerState<T>> Renderable for PickerWidget<M, T, S> {
    type Mount = Focus;

    fn render(&self, area: Rect, buf: &mut Buffer, ctx: Ctx<'_, Of<Self>>) {
        let snapshot = self.matcher.snapshot();
        let framed = self.place.is_some();
        if framed {
            let title = format!(" {} ", self.config.title);
            PopupFrame::block(ctx.runtime().theme()).title(title).render(area, buf);
        }
        let (input_area, preview_area) = self.beside_preview(self.within_frame(area));

        Self::render_input_and_list(
            &self.input,
            &*snapshot,
            self.selected_index,
            &self.config,
            framed,
            input_area,
            buf,
            ctx,
        );

        if let Some(preview_area) = preview_area
            && let Some(preview_widget) = &self.config.preview
        {
            preview_widget.render(preview_area, buf, ctx.in_window());
        }
    }

    fn settle(&mut self, ctx: &mut CtxMut<'_, Of<Self>>) {
        let area = self.preview_area(ctx.area());
        if let Some(preview) = &mut self.config.preview {
            preview.settle(area, &mut ctx.in_window_mut());
        }
    }
}

impl<T: PickerItem, M: PickerMatcher<T>, S: PickerState<T>> PickerWidget<M, T, S> {
    /// `area` inside the frame, when it has one.
    fn within_frame(&self, area: Rect) -> Rect {
        if self.place.is_some() { PopupFrame::inner(area) } else { area }
    }

    /// The input and list in `area`, and the preview beside them when there is one.
    fn beside_preview(&self, area: Rect) -> (Rect, Option<Rect>) {
        if self.config.preview.is_none() {
            return (area, None);
        }
        let chunks = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([Constraint::Percentage(55), Constraint::Percentage(45)])
            .split(area);
        (chunks[0], Some(chunks[1]))
    }

    /// Where the preview is drawn when the picker is drawn in `area`, if there is one.
    fn preview_area(&self, area: Option<Rect>) -> Option<Rect> {
        self.config.preview.as_ref()?;
        let (_, preview) = self.beside_preview(self.within_frame(area?));
        preview
    }

    fn input_area(&self, area: Rect) -> Rect {
        let (beside, _) = self.beside_preview(self.within_frame(area));
        let layout = Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Length(1), Constraint::Min(1)])
            .split(beside);
        layout[0]
    }

    #[allow(clippy::too_many_arguments)]
    fn render_input_and_list(
        input: &InputLine,
        snapshot: &dyn PickerSnapshot<T>,
        selected: usize,
        config: &PickerConfig<T>,
        framed: bool,
        area: Rect,
        buf: &mut Buffer,
        ctx: Ctx<'_, Of<Self>>,
    ) {
        let layout = Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Length(1), Constraint::Min(1)])
            .split(area);

        input.render(layout[0], buf);

        let list_inner = if framed {
            layout[1]
        } else {
            let list_block = Block::default()
                .borders(Borders::ALL)
                .border_style(ctx.runtime().theme().get(ui::BORDER))
                .title(Span::styled(config.title.as_str(), ctx.runtime().theme().get(ui::HEADING)));
            let list_inner = list_block.inner(layout[1]);
            list_block.render(layout[1], buf);
            list_inner
        };

        // Virtualize: only render visible window centered around selected item
        let list_height = list_inner.height as usize;
        let total = snapshot.matched_item_count();

        // Center selection in visible area
        let half_height = list_height / 2;
        let start = selected.saturating_sub(half_height);
        let end = (start + list_height).min(total);
        // Adjust start if end was clamped
        let start = end.saturating_sub(list_height);

        let column_widths = resolve_column_widths(&config.columns, list_inner.width);

        let items: Vec<ListItem> = (start..end)
            .filter_map(|i| snapshot.get_item(i))
            .map(|entry| {
                let row = entry.render_row();
                let display = if row.cells.is_empty() {
                    entry.filter_text()
                } else if column_widths.is_empty() {
                    row.cells.join("  ")
                } else {
                    format_row(&row.cells, &config.columns, &column_widths)
                };
                ListItem::new(display)
            })
            .collect();

        let mut state = ListState::default();
        if total > 0 {
            state.select(Some(selected.saturating_sub(start)));
        }
        let list = List::new(items).highlight_style(ctx.runtime().theme().get(ui::MENU_SELECTED));
        StatefulWidget::render(list, list_inner, buf, &mut state);
    }
}

impl<T: PickerItem, M: PickerMatcher<T>, S: PickerState<T>> Focusable for PickerWidget<M, T, S> {
    fn cursor(&self, area: Rect, _ctx: Ctx<'_, Of<Self>>) -> Option<Cursor> {
        self.input.cursor(self.input_area(area))
    }

    fn handle_input(&mut self, input: &TerminalInput, ctx: &mut CtxMut<'_, Of<Self>>) {
        if self.input.edit(input, &ctx.config().editor) {
            self.query_edited();
        }
    }
}

impl<T: PickerItem, M: PickerMatcher<T>, S: PickerState<T>> Floatable for PickerWidget<M, T, S> {
    fn place(&self, ctx: Ctx<'_, Of<Self>>) -> Option<Rect> {
        let Some(place) = &self.place else { return Some(ctx.window_area()) };
        let matched = self.matcher.snapshot().matched_item_count().max(1);
        // The input line above the matches, inside the frame.
        let chrome = 1 + PopupFrame::CHROME.height;
        let rows = u16::try_from(matched).unwrap_or(u16::MAX).saturating_add(chrome);
        Some(place(ctx.in_window(), rows))
    }
}

#[cfg(test)]
mod tests;
