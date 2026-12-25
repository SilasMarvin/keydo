use std::collections::HashMap;
use std::sync::Arc;

use gen_lsp_types::CompletionItem;
use keydo_core::action::WidgetActionOutcome;
use keydo_core::attachment::Lifetime;
use keydo_core::context::Ctx;
use keydo_core::context::CtxMut;
use keydo_core::context::InWindow;
use keydo_core::context::Of;
use keydo_core::plugin::deps::ratatui::buffer::Buffer;
use keydo_core::plugin::deps::ratatui::layout::Position;
use keydo_core::plugin::deps::ratatui::layout::Rect;
use keydo_core::plugin::deps::ratatui::layout::Size;
use keydo_core::plugin::deps::ratatui::style::Style;
use keydo_core::plugin::deps::ratatui::text::Line;
use keydo_core::plugin::deps::ratatui::text::Span;
use keydo_core::plugin::deps::ratatui::widgets::Widget;
use keydo_core::theme::ui;
use keydo_core::tui::markdown::FenceHighlighter;
use keydo_core::tui::markdown::Header;
use keydo_core::tui::popup::MarkdownPanel;
use keydo_core::tui::popup::PopupFrame;
use keydo_core::tui::popup::Scroll;
use keydo_core::tui::popup::ScrollDirection;
use keydo_core::tui::popup::Side;
use keydo_core::tui::popup::beside;
use keydo_core::tui::widget::Floatable;
use keydo_core::tui::widget::Focus;
use keydo_core::tui::widget::Focusable;
use keydo_core::tui::widget::RenderOnly;
use keydo_core::tui::widget::Renderable;
use keydo_core::tui::widget::editor::Editor;
use keydo_core::window::handle::ActiveHandle;
use keydo_core::window::handle::Handle;
use unicode_segmentation::UnicodeSegmentation;

use super::CompletionDocsWanted;
use super::CompletionList;
use super::Item;
use super::ItemKey;
use super::WantedDocs;
use super::kind_name;
use super::matched_chars;
use super::matching;
use super::reselect;
use super::still_completing;
use crate::apply::Origin;
use crate::servers::status::ServerKey;
use crate::ui::panel::COMPLETION_Z;

/// The widest a label and its detail are drawn before they are cut short.
const LABEL_MAX_WIDTH: usize = 32;
/// Between a label and its kind.
const KIND_GAP: usize = 2;
/// The narrowest documentation worth drawing beside the list.
const DOC_MIN_WIDTH: u16 = 30;
/// A comfortable measure for prose.
const DOC_MAX_WIDTH: u16 = 72;
/// Rows of documentation drawn before it scrolls.
const DOC_MAX_ROWS: u16 = 12;
/// Enough to choose from without covering the code being written.
const MAX_ROWS: usize = 10;

/// The offers for the name being typed, and which one is chosen.
pub struct CompletionPanel {
    /// Each server's latest offers for the name at `start`, in configured server order.
    buckets: Vec<Bucket>,
    /// What the buckets offer for the name as typed, best first, each as its bucket and its
    /// index there.
    rows: Vec<(usize, usize)>,
    selected: usize,
    /// Where the name being completed starts; the list closes once the cursor leaves it.
    start: usize,
    /// What servers answered for the documentation of this name's items.
    documented: HashMap<ItemKey, Option<String>>,
    /// The item whose documentation is being asked for.
    asking: Option<ItemKey>,
    /// The name as typed, whose letters are marked in the labels.
    typed: String,
    /// How wide the widest label and the widest kind among the rows are.
    columns: (usize, usize),
    /// The documentation drawn beside it.
    docs: Option<Handle<CompletionDocs>>,
}

/// The chosen offer's documentation, drawn beside its list.
pub struct CompletionDocs {
    scroll: Scroll,
    /// The item the scroll is for; another one starts from the top.
    scrolled: Option<ItemKey>,
}

/// One server's latest offers.
pub(crate) struct Bucket {
    pub server: Arc<ServerKey>,
    /// The server's place in the file's configured order. Its matches rank above a later
    /// server's, weak matches and the servers' picks aside.
    pub order: usize,
    /// Everything it offered, before the typing narrows it.
    pub items: Arc<[Item]>,
    /// What the items were measured against.
    pub asked: Origin,
}

impl CompletionPanel {
    /// A list of `bucket`'s offers for the name at `start`, narrowed to `typed`.
    pub(crate) fn new(bucket: Bucket, start: usize, typed: &str) -> Self {
        let mut list = Self {
            buckets: Vec::new(),
            rows: Vec::new(),
            selected: 0,
            start,
            documented: HashMap::new(),
            asking: None,
            typed: String::new(),
            columns: (0, 0),
            docs: None,
        };
        list.show(bucket, start, typed);
        list
    }

    /// Replaces `bucket.server`'s offers with `bucket`, asked about the name at `start`,
    /// and narrows every server's to `typed`. Offers about another name are dropped.
    pub(crate) fn show(&mut self, bucket: Bucket, start: usize, typed: &str) {
        // Held by its own answer, so the selection outlives its bucket being replaced. More
        // of the name typed chooses the best match again.
        let previous = self
            .rows
            .get(self.selected)
            .filter(|_| typed == self.typed)
            .map(|&(bucket, index)| (Arc::clone(&self.buckets[bucket].items), index));
        if start != self.start {
            self.buckets.clear();
            self.documented.clear();
            self.asking = None;
            self.start = start;
        }
        self.buckets.retain(|kept| kept.server != bucket.server);
        if !bucket.items.is_empty() {
            let at = self.buckets.partition_point(|kept| kept.order <= bucket.order);
            self.buckets.insert(at, bucket);
        }
        // The buckets are in configured order, so a bucket's place is its server's; the
        // server's own ranking breaks ties.
        let mut ranked: Vec<_> = self
            .buckets
            .iter()
            .enumerate()
            .flat_map(|(at, bucket)| {
                matching(&bucket.items, typed).into_iter().map(move |(fit, i)| (fit, (at, i)))
            })
            .collect();
        ranked.sort_by_key(|&(fit, (at, index))| fit.rank(at, index));
        self.rows = ranked.into_iter().map(|(_, row)| row).collect();
        // The very row while its answer stands; its server and label once that is replaced.
        let exact = previous.as_ref().and_then(|(items, index)| {
            self.rows.iter().position(|&(bucket, at)| {
                at == *index && Arc::ptr_eq(&self.buckets[bucket].items, items)
            })
        });
        let previous = previous.as_ref().map(|(items, index)| &items[*index]);
        self.selected = exact
            .unwrap_or_else(|| reselect(self.rows.iter().map(|&row| self.item(row)), previous));
        self.typed = typed.to_string();
        self.columns = self.rows.iter().fold((0, 0), |(label, kind), &row| {
            let item = self.item(row);
            let kind_width = item.kind.and_then(kind_name).map_or(0, str::len);
            let label_width = labelled(item, LABEL_MAX_WIDTH).iter().map(Span::width).sum();
            (label.max(label_width), kind.max(kind_width))
        });
    }

    fn item(&self, (bucket, index): (usize, usize)) -> &Item {
        &self.buckets[bucket].items[index]
    }

    /// The chosen item's documentation, as it came or as its server sent it on request.
    pub(crate) fn documentation(&self) -> Option<&str> {
        let (item, _) = self.chosen()?;
        if let Some(documentation) = &item.documentation {
            return Some(documentation);
        }
        self.documented.get(&item.key())?.as_deref()
    }

    /// Keeps what a server answered for the documentation of the item `key`.
    pub(crate) fn document(&mut self, key: ItemKey, documentation: Option<String>) {
        if self.asking.as_ref() == Some(&key) {
            self.asking = None;
        }
        self.documented.insert(key, documentation);
    }

    /// Marks the chosen item asked about and returns it, unless it is answered or being asked.
    pub(crate) fn take_question(&mut self) -> Option<(ItemKey, Arc<CompletionItem>)> {
        let (item, _) = self.chosen()?;
        if item.documentation.is_some() {
            return None;
        }
        let sent = Arc::clone(item.resolve.as_ref()?);
        let key = item.key();
        if self.documented.contains_key(&key) || self.asking.as_ref() == Some(&key) {
            return None;
        }
        self.asking = Some(key.clone());
        Some((key, sent))
    }

    /// Whether nothing offered matches the name as typed.
    pub(crate) fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    /// The chosen item, and what its server measured it against.
    pub(crate) fn chosen(&self) -> Option<(&Item, Origin)> {
        let &(bucket, index) = self.rows.get(self.selected)?;
        let bucket = &self.buckets[bucket];
        Some((&bucket.items[index], bucket.asked))
    }

    pub(crate) fn select_next(
        &mut self,
        _: &(),
        _: &mut CtxMut<'_, Of<Self>>,
    ) -> anyhow::Result<WidgetActionOutcome<Self>> {
        self.step(1);
        Ok(WidgetActionOutcome::done())
    }

    pub(crate) fn select_prev(
        &mut self,
        _: &(),
        _: &mut CtxMut<'_, Of<Self>>,
    ) -> anyhow::Result<WidgetActionOutcome<Self>> {
        self.step(-1);
        Ok(WidgetActionOutcome::done())
    }

    /// Moves the selection, wrapping at either end.
    pub(crate) fn step(&mut self, by: isize) {
        let len = self.rows.len() as isize;
        if len > 0 {
            self.selected = (self.selected as isize + by).rem_euclid(len) as usize;
        }
    }

    pub(crate) fn scroll_documentation_down(
        &mut self,
        _: &(),
        ctx: &mut CtxMut<'_, Of<Self>>,
    ) -> anyhow::Result<WidgetActionOutcome<Self>> {
        scroll_documentation(self.docs, ScrollDirection::Down, ctx);
        Ok(WidgetActionOutcome::done())
    }

    pub(crate) fn scroll_documentation_up(
        &mut self,
        _: &(),
        ctx: &mut CtxMut<'_, Of<Self>>,
    ) -> anyhow::Result<WidgetActionOutcome<Self>> {
        scroll_documentation(self.docs, ScrollDirection::Up, ctx);
        Ok(WidgetActionOutcome::done())
    }

    /// The rows `visible` holds, scrolled so the selection stays in view, and its index there.
    fn window(&self, visible: usize) -> (Vec<&Item>, usize) {
        let rows = visible.min(MAX_ROWS).min(self.rows.len());
        let selected = self.selected.min(self.rows.len().saturating_sub(1));
        let first = selected.saturating_sub(rows.saturating_sub(1));
        let shown = self.rows[first..first + rows].iter().map(|&row| self.item(row)).collect();
        (shown, selected - first)
    }

    fn height(&self, main: Rect) -> u16 {
        let rows = MAX_ROWS.min(self.rows.len()) as u16;
        if rows == 0 {
            return 0;
        }
        (rows + PopupFrame::CHROME.height).min(main.height)
    }

    /// As wide as the widest row, so the list is no wider than what it offers.
    fn width(&self) -> u16 {
        let (label, kind) = self.columns;
        let kind = if kind > 0 { KIND_GAP + kind } else { 0 };
        u16::try_from(label + kind).unwrap_or(u16::MAX) + PopupFrame::CHROME.width
    }

    /// `show` given the chosen item's signature over its documentation, when it has either.
    fn with_docs<R>(
        &self,
        language: Option<&str>,
        show: impl FnOnce(&MarkdownPanel) -> R,
    ) -> Option<R> {
        let (item, _) = self.chosen()?;
        let signature = signature(item);
        // A server that gives no signature writes it at the top of the documentation.
        let header = signature
            .as_deref()
            .map_or(Header::OpeningFences, |code| Header::Code { code, language });
        let docs = MarkdownPanel::new(header, self.documentation().unwrap_or_default());
        (!docs.is_empty()).then(|| show(&docs))
    }

    /// Where its host drew the start of the name being completed.
    fn name_cell(&self, ctx: Ctx<'_, Of<Self>>) -> Option<Position> {
        let host = ctx.host()?.typed::<Editor>()?;
        let editor = ctx.read(host.handle())?;
        let area = ctx.area_of(host.handle())?;
        editor.document().laid(area, Some(host.mode()), ctx.in_window()).cell_of(self.start)
    }

    /// Under the name's line within `main`, clear of `avoid`, with its labels under the name.
    fn list_area(
        &self,
        main: Rect,
        avoid: impl IntoIterator<Item = Rect>,
        cursor: Option<Position>,
        name: Option<Position>,
    ) -> Rect {
        let at = labels_at(name, cursor, main);
        let size = Size { width: self.width(), height: self.height(main) };
        beside(main, avoid, at, size, Side::Below)
    }

    /// Where the chosen item's documentation goes beside the list drawn in `list`, if it has
    /// any and there is room.
    fn documentation_beside(
        &self,
        main: Rect,
        cursor: Option<Position>,
        list: Rect,
        language: Option<&str>,
    ) -> Option<Rect> {
        if list.height == 0 {
            return None;
        }
        let below = cursor.is_some_and(|cursor| list.y > cursor.y);
        self.with_docs(language, |docs| documentation_area(main, list, below, docs))?
    }
}

/// Mounts `list` over `editor` while the editor stays focused in the mode it is in, with its
/// documentation attached to it.
pub(crate) fn mount(
    ctx: &mut CtxMut<'_, InWindow>,
    editor: ActiveHandle<Editor>,
    list: CompletionPanel,
) {
    let lifetime = Lifetime::WhileFocusedInMode;
    let list = ctx.attach_floating_focus::<CompletionList, _>(editor, list, COMPLETION_Z, lifetime);
    let docs = CompletionDocs { scroll: Scroll::default(), scrolled: None };
    let docs = ctx.attach_floating_render_only(list, docs, COMPLETION_Z, Lifetime::UntilDetached);
    ctx.reach(list.handle(), move |list| list.docs = Some(docs));
}

/// Asks `docs` to move half the height it is shown at.
fn scroll_documentation(
    docs: Option<Handle<CompletionDocs>>,
    direction: ScrollDirection,
    ctx: &mut CtxMut<'_, Of<CompletionPanel>>,
) {
    if let Some(docs) = docs {
        ctx.reach(docs, move |docs| docs.scroll.ask(direction));
    }
}

impl CompletionDocs {
    /// The list it is attached to, and the language of the editor that list completes in.
    fn list<'a>(
        ctx: Ctx<'a, Of<Self>>,
    ) -> Option<(Handle<CompletionPanel>, &'a CompletionPanel, Option<String>)> {
        let handle = ctx.host()?.typed::<CompletionPanel>()?.handle();
        let list = ctx.read(handle)?;
        let editor = ctx.host_of(handle).and_then(|editor| editor.typed::<Editor>());
        let language = editor.and_then(|editor| ctx.read(editor.handle()));
        Some((handle, list, language.and_then(Editor::language_name)))
    }
}

/// The cell the list's labels start in: under the name, below the cursor's row if it wrapped.
fn labels_at(name: Option<Position>, cursor: Option<Position>, bounds: Rect) -> Option<Position> {
    let at = match name {
        Some(name) => Position { y: cursor.map_or(name.y, |cursor| cursor.y.max(name.y)), ..name },
        None => cursor?,
    };
    Some(PopupFrame::origin_for_text_at(at, bounds))
}

/// Beside `list` on the side that holds `docs`, else the roomier, and as tall as they need.
fn documentation_area(main: Rect, list: Rect, below: bool, docs: &MarkdownPanel) -> Option<Rect> {
    let wanted = docs.wanted_width().clamp(DOC_MIN_WIDTH, DOC_MAX_WIDTH);
    let right = main.right().saturating_sub(list.right());
    let left = list.x.saturating_sub(main.x);
    let on_right = right >= wanted || (left < wanted && right >= left);
    let room = if on_right { right } else { left };
    if room < DOC_MIN_WIDTH {
        return None;
    }
    let width = wanted.min(room);
    let x = if on_right { list.right() } else { list.x - width };
    let tall = if below { main.bottom().saturating_sub(list.y) } else { list.bottom() - main.y };
    let height = docs.height(width, tall.min(DOC_MAX_ROWS + PopupFrame::CHROME.height));
    if height == 0 {
        return None;
    }
    let y = if below { list.y } else { list.bottom() - height };
    Some(Rect { x, y, width, height })
}

/// The signature shown over an item's documentation, unless it says no more than the label.
fn signature(item: &Item) -> Option<String> {
    let detail = item.detail.as_deref()?.trim();
    let name = item.label.split(['(', '<', ' ']).next().unwrap_or(&item.label);
    (!detail.is_empty() && detail.split('<').next() != Some(name)).then(|| detail.to_string())
}

/// An item's label and, after it, its label detail, cut to `width` columns, the detail first.
fn labelled(item: &Item, width: usize) -> Vec<Span<'static>> {
    let label = cut(&item.label, width);
    let room = width.saturating_sub(Line::raw(label.as_str()).width() + 1);
    let detail = item.label_detail.as_deref().filter(|_| room >= 2);
    let mut spans = vec![Span::raw(label)];
    if let Some(detail) = detail {
        spans.push(Span::raw(format!(" {}", cut(detail, room))));
    }
    spans
}

/// `label`, cut to `width` columns with a `…`.
fn cut(label: &str, width: usize) -> String {
    if Line::raw(label).width() <= width {
        return label.to_string();
    }
    let mut cut = String::new();
    let mut used = 0;
    for ch in label.chars() {
        let ch_width = Line::raw(ch.to_string()).width();
        if used + ch_width >= width {
            break;
        }
        cut.push(ch);
        used += ch_width;
    }
    cut.push('…');
    cut
}

impl Renderable for CompletionPanel {
    type Mount = Focus;

    /// Asks for the chosen item's documentation; gone once nothing matches or the name is left.
    fn settle(&mut self, ctx: &mut CtxMut<'_, Of<Self>>) {
        if !self.is_empty() && still_completing(ctx.in_window(), self.start) {
            if let Some((key, item)) = self.take_question() {
                let wanted = WantedDocs { key, item };
                ctx.dispatch_event_here::<CompletionDocsWanted>(wanted);
            }
            return;
        }
        ctx.remove();
    }

    fn render(&self, list: Rect, buf: &mut Buffer, ctx: Ctx<'_, Of<Self>>) {
        if self.rows.is_empty() {
            return;
        }
        let theme = ctx.runtime().theme();
        let block = PopupFrame::block(theme).style(theme.surface(ui::MENU));
        let inner = block.inner(list);
        block.render(list, buf);
        let chosen = theme.get(ui::MENU_SELECTED);
        let dim = theme.get(ui::TEXT_MUTED);
        let matched = theme.get(ui::MENU_MATCH);
        let content = PopupFrame::inner(list);
        let (label_width, _) = self.columns;
        let (rows, cursor) = self.window(usize::from(inner.height));
        let first = self.selected.min(self.rows.len().saturating_sub(1)) - cursor;
        for (row, item) in rows.iter().enumerate() {
            let y = inner.y + row as u16;
            // The chosen row's detail and kind stay readable on the selection.
            let quiet = if row == cursor {
                buf.set_style(Rect { y, height: 1, ..inner }, chosen);
                Style::new()
            } else {
                dim
            };
            let marked = matched_chars(&item.label, &self.typed);
            let mut spans = Vec::new();
            for (at, span) in labelled(item, label_width).into_iter().enumerate() {
                if at > 0 {
                    spans.push(span.style(quiet));
                    continue;
                }
                spans.extend(span.content.graphemes(true).enumerate().map(|(at, grapheme)| {
                    let hit = u32::try_from(at).is_ok_and(|at| marked.contains(&at));
                    Span::styled(grapheme.to_string(), if hit { matched } else { Style::new() })
                }));
            }
            if let Some(kind) = item.kind.and_then(kind_name) {
                let drawn: usize = spans.iter().map(Span::width).sum();
                spans.push(Span::raw(" ".repeat(label_width.saturating_sub(drawn) + KIND_GAP)));
                spans.push(Span::styled(kind, quiet));
            }
            Line::from(spans).render(Rect { y, height: 1, ..content }, buf);
        }
        let total = u16::try_from(self.rows.len()).unwrap_or(u16::MAX);
        let first = u16::try_from(first).unwrap_or(u16::MAX);
        PopupFrame::scrollbar(list, buf, theme, total, first);
    }
}

/// Attached to the editor: its keys arrive as actions bound in its mode, never as raw input.
impl Focusable for CompletionPanel {}

impl Floatable for CompletionPanel {
    fn place(&self, ctx: Ctx<'_, Of<Self>>) -> Option<Rect> {
        let beneath = ctx.placed().filter(|placed| placed.floating).map(|placed| placed.area);
        let name = self.name_cell(ctx);
        Some(self.list_area(ctx.main_area(), beneath, ctx.cursor(), name))
    }
}

impl Renderable for CompletionDocs {
    type Mount = RenderOnly;

    /// Starts another item's documentation from the top, and settles a scroll asked for.
    fn settle(&mut self, ctx: &mut CtxMut<'_, Of<Self>>) {
        let shown = Self::list(ctx.read_only()).map(|(_, list, language)| {
            let rows = ctx
                .area()
                .and_then(|area| list.with_docs(language.as_deref(), |docs| docs.rows(area)));
            (list.chosen().map(|(item, _)| item.key()), rows)
        });
        let (chosen, rows) = shown.unwrap_or_default();
        if chosen != self.scrolled {
            self.scrolled = chosen;
            self.scroll = Scroll::default();
        }
        if self.scroll.is_asked() {
            // Against where the documentation now goes; with none shown, nowhere.
            let (shown, total) = rows.unwrap_or_default();
            self.scroll.settle(shown, total);
        }
    }

    fn render(&self, area: Rect, buf: &mut Buffer, ctx: Ctx<'_, Of<Self>>) {
        let Some((_, list, language)) = Self::list(ctx) else { return };
        let theme = ctx.runtime().theme();
        let highlight = FenceHighlighter::new(ctx.runtime().languages(), theme);
        let scroll = Some(&self.scroll);
        list.with_docs(language.as_deref(), |docs| {
            docs.render(area, buf, theme, &highlight, scroll)
        });
    }
}

impl Floatable for CompletionDocs {
    /// Beside its list, when the chosen item has documentation and there is room.
    fn place(&self, ctx: Ctx<'_, Of<Self>>) -> Option<Rect> {
        let (handle, list, language) = Self::list(ctx)?;
        let beside = ctx.area_of(handle)?;
        list.documentation_beside(ctx.main_area(), ctx.cursor(), beside, language.as_deref())
    }
}

#[cfg(test)]
mod tests;
