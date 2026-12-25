//! Popups beside the text: where a floating widget goes against a cell, the frame popups are
//! drawn in, scrolling, and a panel of markdown, framed as a popup or ruled off as a sidebar.

use ratatui::buffer::Buffer;
use ratatui::layout::Position;
use ratatui::layout::Rect;
use ratatui::layout::Size;
use ratatui::style::Style;
use ratatui::text::Line;
use ratatui::widgets::Block;
use ratatui::widgets::BorderType;
use ratatui::widgets::Borders;
use ratatui::widgets::Widget;

use crate::theme::Theme;
use crate::theme::ui;
use crate::tui::markdown::CodeHighlighter;
use crate::tui::markdown::Header;
use crate::tui::markdown::Layout;
use crate::tui::markdown::MarkdownStyles;
use crate::tui::markdown::NoHighlight;
use crate::tui::markdown::Prose;

/// A popup's least useful height: a border either side of one row.
const LEAST_HEIGHT: u16 = 3;

/// Where a float the user types into stacks: under [`NOTIFICATION_Z`], so a notice about what was
/// typed stays readable.
pub const PROMPT_Z: u8 = 200;

/// Where notifications stack: above every other float.
pub const NOTIFICATION_Z: u8 = 250;

/// Which side of a line a popup prefers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Above,
    Below,
}

impl Side {
    fn other(self) -> Self {
        match self {
            Self::Above => Self::Below,
            Self::Below => Self::Above,
        }
    }
}

/// `size` against the line of `anchor`, from its column, within `bounds`: on `prefer`'s side
/// unless that is short and the other has more room, or the other keeps clear of `avoid` and this
/// does not; shrunk to the room there, and moved left to fit. With no anchor in `bounds`, the
/// bottom-left corner. It can come back shorter than `size`, even empty.
pub fn beside(
    bounds: Rect,
    avoid: impl IntoIterator<Item = Rect>,
    anchor: Option<Position>,
    size: Size,
    prefer: Side,
) -> Rect {
    let Some(anchor) = anchor.filter(|anchor| bounds.contains(*anchor)) else {
        return bottom_left(bounds, size);
    };
    if size.height == 0 {
        return Rect { x: anchor.x, y: anchor.y, width: 0, height: 0 };
    }
    let room = |side| match side {
        Side::Above => anchor.y.saturating_sub(bounds.y),
        Side::Below => bounds.bottom().saturating_sub(anchor.y + 1),
    };
    let width = size.width.min(bounds.width);
    let x = anchor.x.min(bounds.right() - width).max(bounds.x);
    let place = |side| {
        let height = size.height.min(room(side));
        let y = match side {
            Side::Above => anchor.y - height,
            Side::Below => anchor.y + 1,
        };
        Rect { x, y, width, height }
    };
    let short = room(prefer) < size.height && room(prefer.other()) > room(prefer);
    let side = if short { prefer.other() } else { prefer };
    let placed = place(side);
    let avoid: Vec<Rect> = avoid.into_iter().collect();
    let clear = |rect: Rect| !avoid.iter().any(|taken| taken.intersects(rect));
    let other = place(side.other());
    if !clear(placed) && clear(other) && other.height >= LEAST_HEIGHT.min(size.height) {
        return other;
    }
    placed
}

/// `size` in the top-right corner of `bounds`, no wider or taller than it.
pub fn top_right(bounds: Rect, size: Size) -> Rect {
    let width = size.width.min(bounds.width);
    Rect { x: bounds.right() - width, y: bounds.y, width, height: size.height.min(bounds.height) }
}

/// `size` in the bottom-left corner of `bounds`, no wider or taller than it.
pub fn bottom_left(bounds: Rect, size: Size) -> Rect {
    let height = size.height.min(bounds.height);
    if height == 0 {
        return Rect { x: bounds.x, y: bounds.y, width: 0, height: 0 };
    }
    Rect { x: bounds.x, y: bounds.bottom() - height, width: size.width.min(bounds.width), height }
}

/// `size` in the bottom-right corner of `bounds`, no wider or taller than it.
pub fn bottom_right(bounds: Rect, size: Size) -> Rect {
    let (width, height) = (size.width.min(bounds.width), size.height.min(bounds.height));
    Rect { x: bounds.right() - width, y: bounds.bottom() - height, width, height }
}

/// The frame popups are drawn in: a rounded border and a column of padding inside it.
pub struct PopupFrame;

impl PopupFrame {
    pub const BORDER: u16 = 1;
    pub const PADDING: u16 = 1;
    /// What the frame adds to the text it holds.
    pub const CHROME: Size =
        Size { width: 2 * (Self::BORDER + Self::PADDING), height: 2 * Self::BORDER };

    /// The border, in `ui.border`. The window has filled the popup with `ui.popup`; a list beside
    /// the text, such as completion, fills itself with [`Theme::surface`] of `ui.menu`.
    pub fn block(theme: &Theme) -> Block<'static> {
        Block::default()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(theme.get(ui::BORDER))
            .title_style(theme.get(ui::HEADING))
    }

    /// Where a popup framed in `area` writes: inside its border and padding.
    pub fn inner(area: Rect) -> Rect {
        let inset = Self::BORDER + Self::PADDING;
        Rect {
            x: area.x + inset,
            y: area.y + Self::BORDER,
            width: area.width.saturating_sub(Self::CHROME.width),
            height: area.height.saturating_sub(Self::CHROME.height),
        }
    }

    /// Where to place a framed popup so its text starts in `text`'s column, inside `bounds`.
    pub fn origin_for_text_at(text: Position, bounds: Rect) -> Position {
        let x = text.x.saturating_sub(Self::BORDER + Self::PADDING).max(bounds.x);
        Position { x, y: text.y }
    }

    /// A thumb down the right border of the popup framed in `area`, in `ui.scrollbar`, when its
    /// inside shows fewer than `total` rows, from row `top`.
    pub fn scrollbar(area: Rect, buf: &mut Buffer, theme: &Theme, total: u16, top: u16) {
        if area.width == 0 {
            return;
        }
        let track = Rect { x: area.right() - 1, width: 1, ..Self::inner(area) };
        thumb(track, buf, theme, total, top);
    }
}

/// A thumb down the one-column `track`, in `ui.scrollbar`, when it is shorter than `total`
/// rows, for the rows from `top`.
fn thumb(track: Rect, buf: &mut Buffer, theme: &Theme, total: u16, top: u16) {
    let shown = track.height;
    if total <= shown || shown == 0 || track.width == 0 {
        return;
    }
    let top = top.min(total - shown);
    let thumb = (u32::from(shown) * u32::from(shown) / u32::from(total)).max(1) as u16;
    let travel = u32::from(shown - thumb);
    let offset = (u32::from(top) * travel / u32::from(total - shown)) as u16;
    let style = theme.get(ui::SCROLLBAR);
    let style = Style { bg: None, ..style };
    let first = track.y + offset;
    for y in first..first + thumb {
        buf[(track.x, y)].set_symbol("┃").set_style(style);
    }
}

/// What a [`MarkdownPanel`] is drawn in.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum PanelFrame {
    /// A [`PopupFrame`], for a panel floating over the text.
    #[default]
    Popup,
    /// A rule down its left edge, in `ui.border`, and a column of padding either side of the
    /// text, for a panel docked to the right of the text.
    LeftRule,
}

impl PanelFrame {
    /// What the frame adds to the text it holds.
    pub fn chrome(self) -> Size {
        match self {
            Self::Popup => PopupFrame::CHROME,
            Self::LeftRule => Size { width: 3, height: 0 },
        }
    }

    /// Where a panel framed in `area` writes.
    pub fn inner(self, area: Rect) -> Rect {
        match self {
            Self::Popup => PopupFrame::inner(area),
            Self::LeftRule => Rect {
                x: area.x + 2,
                width: area.width.saturating_sub(self.chrome().width),
                ..area
            },
        }
    }

    /// Draws the frame over `area`: a popup on what the window filled it with, a docked panel on
    /// the editor's background.
    pub fn render(self, area: Rect, buf: &mut Buffer, theme: &Theme) {
        match self {
            Self::Popup => PopupFrame::block(theme).render(area, buf),
            Self::LeftRule => {
                Block::default()
                    .borders(Borders::LEFT)
                    .border_style(theme.get(ui::BORDER))
                    .style(theme.base())
                    .render(area, buf);
            }
        }
    }

    /// A thumb down the frame's edge, as [`PopupFrame::scrollbar`] draws one.
    pub fn scrollbar(self, area: Rect, buf: &mut Buffer, theme: &Theme, total: u16, top: u16) {
        match self {
            Self::Popup => PopupFrame::scrollbar(area, buf, theme, total, top),
            Self::LeftRule => {
                thumb(Rect { width: area.width.min(1), ..area }, buf, theme, total, top);
            }
        }
    }
}

/// Which way to scroll.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScrollDirection {
    Up,
    Down,
}

/// How far a popup's text is scrolled: where it was last settled, and the moves asked for since.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Scroll {
    top: u16,
    asked: Vec<ScrollDirection>,
}

impl Scroll {
    /// The first row shown when `shown` of `total` rows fit: each move asked for goes half the
    /// rows shown, no further than the last row reaching the bottom.
    pub fn top(&self, shown: u16, total: u16) -> u16 {
        let half = (shown / 2).max(1);
        let last = total.saturating_sub(shown);
        self.asked.iter().fold(self.top.min(last), |top, direction| match direction {
            ScrollDirection::Down => top.saturating_add(half).min(last),
            ScrollDirection::Up => top.saturating_sub(half),
        })
    }

    /// Asks to move half the rows shown. Takes no size, so anything can ask.
    pub fn ask(&mut self, direction: ScrollDirection) {
        self.asked.push(direction);
    }

    /// Whether a move was asked for and not yet settled.
    pub fn is_asked(&self) -> bool {
        !self.asked.is_empty()
    }

    /// Saves where the moves asked for leave it when `shown` of `total` rows fit.
    pub fn settle(&mut self, shown: u16, total: u16) {
        self.top = self.top(shown, total);
        self.asked.clear();
    }
}

/// A framed panel of markdown, opened by a header, which scrolls.
#[derive(Debug, Clone, Copy)]
pub struct MarkdownPanel<'a> {
    header: Header<'a>,
    markdown: &'a str,
    frame: PanelFrame,
    code_indent: u16,
}

impl<'a> MarkdownPanel<'a> {
    /// A popup, its code blocks set in as [`Layout::new`] sets them.
    pub fn new(header: Header<'a>, markdown: &'a str) -> Self {
        let code_indent = Layout::new(None).code_indent;
        Self { header, markdown, frame: PanelFrame::Popup, code_indent }
    }

    /// Drawn in `frame`.
    pub fn frame(self, frame: PanelFrame) -> Self {
        Self { frame, ..self }
    }

    /// Code blocks `columns` in from the prose around them.
    pub fn code_indent(self, columns: u16) -> Self {
        Self { code_indent: columns, ..self }
    }

    /// Whether there is nothing to show.
    pub fn is_empty(&self) -> bool {
        let header = matches!(self.header, Header::Code { code, .. } if !code.trim().is_empty());
        !header && self.markdown.trim().is_empty()
    }

    /// How wide the panel is, frame included, to show its longest line whole.
    pub fn wanted_width(&self) -> u16 {
        let longest = self.laid_out(None).lines().iter().map(Line::width).max().unwrap_or(0);
        u16::try_from(longest).unwrap_or(u16::MAX).saturating_add(self.frame.chrome().width)
    }

    /// How tall the panel is at `width`, at most `max_height`, frame included, so its last row
    /// shown is neither blank nor a heading; `0` with nothing to show.
    pub fn height(&self, width: u16, max_height: u16) -> u16 {
        let chrome = self.frame.chrome();
        let prose = self.laid_out(Some(width.saturating_sub(chrome.width)));
        let rows = max_height.saturating_sub(chrome.height);
        let shown = u16::try_from(prose.rows_to_show(usize::from(rows))).unwrap_or(u16::MAX);
        if shown == 0 { 0 } else { shown + chrome.height }
    }

    /// Where the panel goes within `bounds` against the line of `text`, its text starting in that
    /// column, at most `max` big, on the side [`beside`] picks; as tall as the room it gets
    /// allows, so its last row shown is neither blank nor a heading.
    pub fn beside(
        &self,
        bounds: Rect,
        avoid: impl IntoIterator<Item = Rect>,
        text: Option<Position>,
        max: Size,
        prefer: Side,
    ) -> Rect {
        let width = self.wanted_width().min(max.width).min(bounds.width);
        let height = self.height(width, max.height.min(bounds.height));
        let anchor = text.map(|text| PopupFrame::origin_for_text_at(text, bounds));
        let placed = beside(bounds, avoid, anchor, Size { width, height }, prefer);
        if placed.height >= height {
            return placed;
        }
        let fitted = self.height(width, placed.height);
        let above = anchor.is_none_or(|anchor| placed.bottom() <= anchor.y);
        let y = if above { placed.bottom() - fitted } else { placed.y };
        Rect { y, height: fitted, ..placed }
    }

    /// How many rows the header and the rule under it take at `width`.
    pub fn header_rows(&self, width: u16) -> u16 {
        let prose = self.laid_out(Some(width.saturating_sub(self.frame.chrome().width)));
        u16::try_from(prose.header_rows()).unwrap_or(u16::MAX)
    }

    /// Draws it framed in `area`, from where `scroll` left it, or from its top with no scrollbar
    /// when it does not scroll.
    pub fn render(
        &self,
        area: Rect,
        buf: &mut Buffer,
        theme: &Theme,
        highlight: &dyn CodeHighlighter,
        scroll: Option<&Scroll>,
    ) {
        let text = self.frame.inner(area);
        let styles = MarkdownStyles::from_theme(theme);
        let layout = self.layout(Some(text.width));
        let prose = Prose::from_markdown(self.header, self.markdown, layout, &styles, highlight);
        let total = u16::try_from(prose.lines().len()).unwrap_or(u16::MAX);
        self.frame.render(area, buf, theme);
        let top = scroll.map_or(0, |scroll| {
            let top = scroll.top(text.height, total);
            self.frame.scrollbar(area, buf, theme, total, top);
            top
        });
        prose.render_from(top, text, buf);
    }

    /// The rows of text `area` shows and the rows there are, for a [`Scroll`].
    pub fn rows(&self, area: Rect) -> (u16, u16) {
        let text = self.frame.inner(area);
        let total = self.laid_out(Some(text.width)).lines().len();
        (text.height, u16::try_from(total).unwrap_or(u16::MAX))
    }

    fn layout(&self, width: Option<u16>) -> Layout {
        Layout::new(width).code_indent(self.code_indent)
    }

    fn laid_out(&self, width: Option<u16>) -> Prose {
        let styles = MarkdownStyles::default();
        Prose::from_markdown(self.header, self.markdown, self.layout(width), &styles, &NoHighlight)
    }
}

#[cfg(test)]
mod tests;
