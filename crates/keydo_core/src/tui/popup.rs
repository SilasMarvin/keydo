//! Popups beside the text: where a floating widget goes against a cell, the frame popups are
//! drawn in, scrolling, and a framed panel of markdown.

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
use crate::tui::markdown::CodeHighlighter;
use crate::tui::markdown::Header;
use crate::tui::markdown::MarkdownStyles;
use crate::tui::markdown::NoHighlight;
use crate::tui::markdown::Prose;
use crate::tui::widget::FloatSpace;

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

impl FloatSpace<'_> {
    /// `size` against the line of `anchor`, from its column, within the main area: on `prefer`'s
    /// side unless that is short and the other has more room, or the other keeps clear of the
    /// floats beneath and this does not; shrunk to the room there, and moved left to fit. With no
    /// anchor in the main area, the bottom-left corner. It can come back shorter than `size`, even
    /// empty.
    pub fn beside(&self, anchor: Option<Position>, size: Size, prefer: Side) -> Rect {
        let bounds = self.main;
        let Some(anchor) = anchor.filter(|anchor| bounds.contains(*anchor)) else {
            return self.bottom_left(size);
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
        let clear = |rect: Rect| !self.beneath.iter().any(|(_, taken)| taken.intersects(rect));
        let other = place(side.other());
        if !clear(placed) && clear(other) && other.height >= LEAST_HEIGHT.min(size.height) {
            return other;
        }
        placed
    }

    /// `size` in the top-right corner of the main area, no wider or taller than it.
    pub fn top_right(&self, size: Size) -> Rect {
        let bounds = self.main;
        let width = size.width.min(bounds.width);
        Rect {
            x: bounds.right() - width,
            y: bounds.y,
            width,
            height: size.height.min(bounds.height),
        }
    }

    /// `size` in the bottom-left corner of the main area, no wider or taller than it.
    pub fn bottom_left(&self, size: Size) -> Rect {
        let bounds = self.main;
        let height = size.height.min(bounds.height);
        if height == 0 {
            return Rect { x: bounds.x, y: bounds.y, width: 0, height: 0 };
        }
        Rect {
            x: bounds.x,
            y: bounds.bottom() - height,
            width: size.width.min(bounds.width),
            height,
        }
    }
}

/// The frame popups are drawn in: a rounded border and a column of padding inside it.
pub struct PopupFrame;

impl PopupFrame {
    pub const BORDER: u16 = 1;
    pub const PADDING: u16 = 1;
    /// What the frame adds to the text it holds.
    pub const CHROME: Size =
        Size { width: 2 * (Self::BORDER + Self::PADDING), height: 2 * Self::BORDER };

    /// The border, in `ui.popup.border`, over the editor's own background: a fill of its own
    /// would show half a cell outside the border's line.
    pub fn block(theme: &Theme) -> Block<'static> {
        let background = theme.try_get("ui.background").unwrap_or_default();
        let text = theme.try_get("ui.text").unwrap_or_default();
        let border =
            theme.try_get_exact("ui.popup.border").unwrap_or_else(|| theme.get("ui.text.muted"));
        Block::default()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(border)
            .style(Style { fg: text.fg, bg: background.bg, ..Style::new() })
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

    /// A thumb down the right border of the popup framed in `area`, in `ui.menu.scroll`, when its
    /// inside shows fewer than `total` rows, from row `top`.
    pub fn scrollbar(area: Rect, buf: &mut Buffer, theme: &Theme, total: u16, top: u16) {
        let shown = Self::inner(area).height;
        if total <= shown || shown == 0 || area.width == 0 {
            return;
        }
        let top = top.min(total - shown);
        let thumb = (u32::from(shown) * u32::from(shown) / u32::from(total)).max(1) as u16;
        let travel = u32::from(shown - thumb);
        let offset = (u32::from(top) * travel / u32::from(total - shown)) as u16;
        let style = theme.try_get("ui.menu.scroll").unwrap_or_else(|| theme.get("ui.text.muted"));
        let style = Style { bg: None, ..style };
        let (x, first) = (area.right() - 1, area.y + Self::BORDER + offset);
        for y in first..first + thumb {
            buf[(x, y)].set_symbol("┃").set_style(style);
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

/// A framed popup of markdown, opened by a header, which scrolls.
#[derive(Debug, Clone, Copy)]
pub struct MarkdownPanel<'a> {
    header: Header<'a>,
    markdown: &'a str,
}

impl<'a> MarkdownPanel<'a> {
    pub fn new(header: Header<'a>, markdown: &'a str) -> Self {
        Self { header, markdown }
    }

    /// Whether there is nothing to show.
    pub fn is_empty(&self) -> bool {
        let header = matches!(self.header, Header::Code { code, .. } if !code.trim().is_empty());
        !header && self.markdown.trim().is_empty()
    }

    /// How wide the panel is, frame included, to show its longest line whole.
    pub fn wanted_width(&self) -> u16 {
        let longest = self.laid_out(None).lines().iter().map(Line::width).max().unwrap_or(0);
        u16::try_from(longest).unwrap_or(u16::MAX).saturating_add(PopupFrame::CHROME.width)
    }

    /// How tall the panel is at `width`, at most `max_height`, frame included, so its last row
    /// shown is neither blank nor a heading; `0` with nothing to show.
    pub fn height(&self, width: u16, max_height: u16) -> u16 {
        let prose = self.laid_out(Some(width.saturating_sub(PopupFrame::CHROME.width)));
        let rows = max_height.saturating_sub(PopupFrame::CHROME.height);
        let shown = u16::try_from(prose.rows_to_show(usize::from(rows))).unwrap_or(u16::MAX);
        if shown == 0 { 0 } else { shown + PopupFrame::CHROME.height }
    }

    /// Where the panel goes against the line of `text`, its text starting in that column, at most
    /// `max` big, on the side `FloatSpace::beside` picks; as tall as the room it gets allows, so
    /// its last row shown is neither blank nor a heading.
    pub fn beside(
        &self,
        space: &FloatSpace<'_>,
        text: Option<Position>,
        max: Size,
        prefer: Side,
    ) -> Rect {
        let width = self.wanted_width().min(max.width).min(space.main.width);
        let height = self.height(width, max.height.min(space.main.height));
        let anchor = text.map(|text| PopupFrame::origin_for_text_at(text, space.main));
        let placed = space.beside(anchor, Size { width, height }, prefer);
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
        let prose = self.laid_out(Some(width.saturating_sub(PopupFrame::CHROME.width)));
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
        let text = PopupFrame::inner(area);
        let styles = MarkdownStyles::from_theme(theme);
        let prose =
            Prose::from_markdown(self.header, self.markdown, Some(text.width), &styles, highlight);
        let total = u16::try_from(prose.lines().len()).unwrap_or(u16::MAX);
        PopupFrame::block(theme).render(area, buf);
        let top = scroll.map_or(0, |scroll| {
            let top = scroll.top(text.height, total);
            PopupFrame::scrollbar(area, buf, theme, total, top);
            top
        });
        prose.render_from(top, text, buf);
    }

    /// The rows of text `area` shows and the rows there are, for a [`Scroll`].
    pub fn rows(&self, area: Rect) -> (u16, u16) {
        let text = PopupFrame::inner(area);
        let total = self.laid_out(Some(text.width)).lines().len();
        (text.height, u16::try_from(total).unwrap_or(u16::MAX))
    }

    fn laid_out(&self, width: Option<u16>) -> Prose {
        let styles = MarkdownStyles::default();
        Prose::from_markdown(self.header, self.markdown, width, &styles, &NoHighlight)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tui::widget::FloatCursor;

    /// A 100 by 40 window, nothing docked, with the cursor drawn at `cursor`.
    fn space(cursor: Option<Position>) -> FloatSpace<'static> {
        FloatSpace { cursor: FloatCursor::at(cursor), ..FloatSpace::bare(Rect::new(0, 0, 100, 40)) }
    }

    fn beside_cursor(space: FloatSpace<'_>, width: u16, height: u16, side: Side) -> Rect {
        space.beside(space.cursor.get(), Size { width, height }, side)
    }

    fn at(x: u16, y: u16) -> Option<Position> {
        Some(Position { x, y })
    }

    #[test]
    fn a_top_right_popup_sits_in_the_corner_of_the_main_area() {
        let docked = FloatSpace { main: Rect::new(0, 1, 100, 38), ..space(None) };

        assert_eq!(docked.top_right(Size { width: 30, height: 5 }), Rect::new(70, 1, 30, 5));
    }

    #[test]
    fn a_top_right_popup_shrinks_to_the_main_area() {
        let small = FloatSpace { main: Rect::new(2, 0, 20, 4), ..space(None) };

        assert_eq!(small.top_right(Size { width: 30, height: 9 }), Rect::new(2, 0, 20, 4));
    }

    #[test]
    fn a_popup_sits_on_the_side_it_asks_for_from_the_anchors_column() {
        assert_eq!(beside_cursor(space(at(10, 20)), 30, 5, Side::Above), Rect::new(10, 15, 30, 5));
        assert_eq!(beside_cursor(space(at(10, 20)), 30, 5, Side::Below), Rect::new(10, 21, 30, 5));
    }

    #[test]
    fn a_popup_without_room_goes_to_the_roomier_side() {
        assert_eq!(beside_cursor(space(at(0, 2)), 30, 5, Side::Above).y, 3, "too near the top");
        let near_bottom = beside_cursor(space(at(0, 37)), 30, 5, Side::Below);
        assert_eq!(near_bottom, Rect::new(0, 32, 30, 5), "too near the bottom");
    }

    #[test]
    fn a_popup_too_tall_for_either_side_shrinks_to_the_roomier_one() {
        let area = beside_cursor(space(at(0, 10)), 30, 60, Side::Above);

        assert_eq!((area.y, area.height), (11, 29), "below has 29 rows, above 10");
    }

    #[test]
    fn a_popup_near_the_right_edge_moves_left_to_fit() {
        assert_eq!(beside_cursor(space(at(90, 20)), 30, 5, Side::Below).x, 70);
    }

    #[test]
    fn a_popup_with_no_anchor_takes_the_bottom_left() {
        assert_eq!(beside_cursor(space(None), 30, 5, Side::Above), Rect::new(0, 35, 30, 5));
    }

    #[test]
    fn a_popup_keeps_out_of_the_docked_widgets() {
        let docked = FloatSpace { main: Rect::new(0, 0, 100, 39), ..space(at(0, 36)) };

        assert_eq!(beside_cursor(docked, 30, 5, Side::Below).y, 31, "above, clear of the last row");
    }

    #[test]
    fn an_anchor_in_a_docked_widget_is_no_anchor() {
        let docked = FloatSpace { main: Rect::new(0, 0, 100, 39), ..space(at(10, 39)) };

        assert_eq!(beside_cursor(docked, 30, 5, Side::Above), Rect::new(0, 34, 30, 5));
    }

    #[test]
    fn a_popup_keeps_clear_of_one_already_up_when_the_other_side_holds_it() {
        let signature = [(1, Rect::new(0, 30, 70, 3))];
        let space = FloatSpace { beneath: &signature, ..space(at(0, 33)) };

        let completion = beside_cursor(space, 60, 12, Side::Below);

        assert_eq!(completion, Rect::new(0, 34, 60, 6), "below, shrunk, rather than over it");
    }

    #[test]
    fn a_popup_with_nowhere_clear_to_go_takes_its_own_side() {
        let signature = [(1, Rect::new(0, 2, 70, 3))];
        let space = FloatSpace { beneath: &signature, ..space(at(0, 1)) };

        assert_eq!(beside_cursor(space, 60, 12, Side::Below).y, 2, "one row above holds nothing");
    }

    #[test]
    fn a_popup_stays_inside_a_window_that_does_not_start_at_the_origin() {
        let cursor = FloatCursor::at(at(12, 6));
        let space = FloatSpace { cursor, ..FloatSpace::bare(Rect::new(10, 5, 50, 20)) };

        let area = beside_cursor(space, 80, 5, Side::Above);

        assert_eq!(area, Rect::new(10, 7, 50, 5), "turned below, and no wider than the window");
    }

    #[test]
    fn an_empty_popup_takes_no_room() {
        assert_eq!(beside_cursor(space(at(4, 9)), 30, 0, Side::Above).area(), 0);
    }

    #[test]
    fn text_in_a_framed_popup_starts_in_the_column_it_is_placed_for() {
        let bounds = Rect::new(0, 0, 100, 40);

        assert_eq!(PopupFrame::origin_for_text_at(Position { x: 10, y: 3 }, bounds).x, 8);
        assert_eq!(PopupFrame::origin_for_text_at(Position { x: 1, y: 3 }, bounds).x, 0);
    }

    #[test]
    fn scrolling_by_half_stops_at_either_end() {
        let mut scroll = Scroll::default();

        scroll.ask(ScrollDirection::Down);
        scroll.ask(ScrollDirection::Down);
        scroll.ask(ScrollDirection::Down);
        assert_eq!(scroll.top(10, 25), 15, "the last row at the bottom");
        scroll.settle(10, 25);
        scroll.ask(ScrollDirection::Up);
        assert_eq!(scroll.top(10, 25), 10);
    }

    fn panel<'a>(header: Option<&'a str>, markdown: &'a str) -> MarkdownPanel<'a> {
        let header = header.map_or(Header::Absent, |code| Header::Code { code, language: None });
        MarkdownPanel::new(header, markdown)
    }

    #[test]
    fn nothing_to_show_is_empty() {
        assert!(panel(Some("  "), "\n").is_empty());
        assert!(!panel(None, "Text.").is_empty());
        assert!(!panel(Some("fn a()"), "").is_empty());
    }

    #[test]
    fn a_panel_is_as_wide_as_its_longest_line_and_its_frame() {
        assert_eq!(panel(None, "one\n\nthree").wanted_width(), 5 + PopupFrame::CHROME.width);
    }

    #[test]
    fn a_panel_is_as_tall_as_its_lines_and_its_frame_up_to_its_most() {
        let shown = panel(None, "one\n\ntwo\n\nthree");
        let chrome = PopupFrame::CHROME.height;

        assert_eq!(shown.height(20, 40), 5 + chrome);
        assert_eq!(shown.height(20, 2 + chrome), 1 + chrome, "ending on a blank line");
        assert_eq!(panel(None, "").height(20, 40), 0);
    }

    #[test]
    fn a_panel_cut_short_by_the_room_still_ends_on_text() {
        let shown = panel(None, "one\n\ntwo\n\nthree");
        let space = FloatSpace { main: Rect::new(0, 0, 40, 6), ..space(at(2, 0)) };

        let area =
            shown.beside(&space, space.cursor.get(), Size { width: 40, height: 40 }, Side::Below);

        assert_eq!(area.height, 3 + PopupFrame::CHROME.height, "one, blank, two; not a blank last");
        assert_eq!(area.y, 1);
    }

    #[test]
    fn a_panel_above_its_line_stays_against_it_when_cut_short() {
        let shown = panel(None, "one\n\ntwo\n\nthree");
        let space = FloatSpace { main: Rect::new(0, 0, 40, 7), ..space(at(2, 6)) };

        let area =
            shown.beside(&space, space.cursor.get(), Size { width: 40, height: 40 }, Side::Above);

        assert_eq!(area.bottom(), 6);
        assert_eq!(area.height, 3 + PopupFrame::CHROME.height);
    }

    #[test]
    fn moves_asked_for_are_taken_in_turn_each_stopping_at_an_end() {
        let mut scroll = Scroll::default();
        scroll.ask(ScrollDirection::Down);
        scroll.settle(10, 25);

        // The first has nowhere to go; netted against the second, neither would move.
        scroll.ask(ScrollDirection::Up);
        scroll.ask(ScrollDirection::Up);
        scroll.ask(ScrollDirection::Down);

        assert_eq!(scroll.top(10, 25), 5);
        assert!(scroll.is_asked());
        scroll.settle(10, 25);
        assert!(!scroll.is_asked());
        assert_eq!(scroll.top(10, 25), 5);
    }

    #[test]
    fn a_scroll_past_the_end_of_shorter_text_shows_its_last_rows() {
        let mut scroll = Scroll::default();
        scroll.ask(ScrollDirection::Down);
        scroll.ask(ScrollDirection::Down);
        scroll.settle(10, 25);

        assert_eq!(scroll.top(10, 12), 2);
    }

    #[test]
    fn a_header_takes_its_rows_and_its_rule() {
        assert_eq!(panel(Some("fn a()"), "Text.").header_rows(20), 2);
        assert_eq!(panel(None, "Text.").header_rows(20), 0);
    }
}
