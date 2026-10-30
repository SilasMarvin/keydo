//! Where the panels about the cursor are drawn, and their frame.

use keydo_core::plugin::deps::ratatui::buffer::Buffer;
use keydo_core::plugin::deps::ratatui::layout::Rect;
use keydo_core::plugin::deps::ratatui::style::Style;
use keydo_core::plugin::deps::ratatui::widgets::Block;
use keydo_core::plugin::deps::ratatui::widgets::BorderType;
use keydo_core::plugin::deps::ratatui::widgets::Borders;
use keydo_core::theme::Theme;
use keydo_core::tui::widget::FloatSpace;
use keydo_core::tui::widget::editor::Editor;

/// Where the panels stack, lowest first: what the user asked for covers what came unasked.
pub(crate) const LOADING_Z: u8 = 240;
pub(crate) const SIGNATURE_Z: u8 = 244;
pub(crate) const HOVER_Z: u8 = 245;
pub(crate) const COMPLETION_Z: u8 = 246;

/// Clear of the status line.
pub(crate) const BOTTOM_MARGIN: u16 = 1;

/// The border around a panel.
pub(crate) const BORDER: u16 = 1;
/// The columns between a panel's border and its text.
pub(crate) const PADDING: u16 = 1;

/// A bordered panel's least useful height: its border and one row.
const LEAST_HEIGHT: u16 = 3;

/// Which side of the cursor's line a panel prefers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Side {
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

/// The cell a framed panel is placed from so its text starts in `at`'s column, its border and
/// padding to the left, inside `left`.
pub(crate) fn framed_at((column, line): (u16, u16), left: u16) -> (u16, u16) {
    (column.saturating_sub(BORDER + PADDING).max(left), line)
}

/// `width` by `height` from `at`'s column against its line, preferring `side`.
pub(crate) fn beside(
    space: FloatSpace<'_>,
    at: Option<(u16, u16)>,
    width: u16,
    height: u16,
    side: Side,
) -> Rect {
    let full = space.full;
    let Some((column, line)) = at else { return bottom_left(full, width, height) };
    if height == 0 {
        return Rect { x: column, y: line, width: 0, height: 0 };
    }
    let bottom = full.y + full.height.saturating_sub(BOTTOM_MARGIN);
    let room = |side| match side {
        Side::Above => line.saturating_sub(full.y),
        Side::Below => bottom.saturating_sub(line + 1),
    };
    let width = width.min(full.width);
    let x = column.min(full.x + full.width - width).max(full.x);
    let place = |side| {
        let height = height.min(room(side));
        let y = match side {
            Side::Above => line - height,
            Side::Below => line + 1,
        };
        Rect { x, y, width, height }
    };
    // Turned over when its own side is short and the other has more room.
    let side =
        if room(side) < height && room(side.other()) > room(side) { side.other() } else { side };
    let placed = place(side);
    // Turned over again to keep clear of a panel already up, if the other side can hold it.
    let clear = |rect: Rect| !space.beneath.iter().any(|taken| taken.intersects(rect));
    let other = place(side.other());
    if !clear(placed) && clear(other) && other.height >= LEAST_HEIGHT.min(height) {
        return other;
    }
    placed
}

/// The bottom-left corner of `full`, `height` tall and no wider than `width`.
pub(crate) fn bottom_left(full: Rect, width: u16, height: u16) -> Rect {
    if height == 0 {
        return Rect { x: full.x, y: full.y, width: 0, height: 0 };
    }
    Rect {
        x: full.x,
        y: full.y + full.height.saturating_sub(height + BOTTOM_MARGIN),
        width: full.width.min(width),
        height,
    }
}

/// `top` moved half of `drawn` lines, stopping where the last of `lines` reaches the bottom.
pub(crate) fn scrolled_by_half(top: u16, (drawn, lines): (u16, u16), down: bool) -> u16 {
    let half = (drawn / 2).max(1);
    if down {
        top.saturating_add(half).min(lines.saturating_sub(drawn))
    } else {
        top.saturating_sub(half)
    }
}

/// A panel's border, filled with the editor's background: a fill of its own would show half a
/// cell outside the border's line.
pub(crate) fn frame(theme: &Theme) -> Block<'static> {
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

/// Where a panel framed in `area` writes: inside its border and padding.
pub(crate) fn text_area(area: Rect) -> Rect {
    let inset = BORDER + PADDING;
    Rect {
        x: area.x + inset,
        y: area.y + BORDER,
        width: area.width.saturating_sub(2 * inset),
        height: area.height.saturating_sub(2 * BORDER),
    }
}

/// A thumb down `area`'s right border, when only its inside's height of `total` rows from `top`
/// show.
pub(crate) fn scrollbar(area: Rect, buf: &mut Buffer, theme: &Theme, total: u16, top: u16) {
    let drawn = area.height.saturating_sub(2 * BORDER);
    if total <= drawn || drawn == 0 || area.width == 0 {
        return;
    }
    let top = top.min(total - drawn);
    let thumb = (u32::from(drawn) * u32::from(drawn) / u32::from(total)).max(1) as u16;
    let travel = u32::from(drawn - thumb);
    let offset = (u32::from(top) * travel / u32::from(total - drawn)) as u16;
    let style = theme.try_get("ui.menu.scroll").unwrap_or_else(|| theme.get("ui.text.muted"));
    let style = Style { bg: None, ..style };
    let (x, first) = (area.right() - 1, area.y + BORDER + offset);
    for y in first..first + thumb {
        buf[(x, y)].set_symbol("┃").set_style(style);
    }
}

/// The language of the text in `space`'s host, which its code is written in.
pub(crate) fn language_of(space: FloatSpace<'_>) -> Option<String> {
    let editor = space.host?.as_any().downcast_ref::<Editor>()?;
    let buffer = editor.document.buffer.read();
    buffer.language.as_ref().map(|language| language.config.name.clone())
}

/// `full` with no cursor drawn in it.
#[cfg(test)]
pub(crate) fn unanchored(full: Rect) -> FloatSpace<'static> {
    FloatSpace { full, cursor: None, beneath: &[], host: None }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn beside_cursor(space: FloatSpace<'_>, width: u16, height: u16, side: Side) -> Rect {
        beside(space, space.cursor, width, height, side)
    }

    /// A 100 by 40 window with the cursor drawn at `cursor`.
    fn space(cursor: Option<(u16, u16)>) -> FloatSpace<'static> {
        FloatSpace { full: Rect::new(0, 0, 100, 40), cursor, beneath: &[], host: None }
    }

    #[test]
    fn a_panel_sits_on_the_side_it_asks_for_from_the_cursors_column() {
        let above = beside_cursor(space(Some((10, 20))), 30, 5, Side::Above);
        let below = beside_cursor(space(Some((10, 20))), 30, 5, Side::Below);

        assert_eq!(above, Rect::new(10, 15, 30, 5));
        assert_eq!(below, Rect::new(10, 21, 30, 5));
    }

    #[test]
    fn a_panel_without_room_goes_to_the_roomier_side() {
        assert_eq!(beside_cursor(space(Some((0, 2))), 30, 5, Side::Above).y, 3, "too near the top");
        assert_eq!(
            beside_cursor(space(Some((0, 37))), 30, 5, Side::Below),
            Rect::new(0, 32, 30, 5),
            "too near the status line"
        );
    }

    #[test]
    fn a_panel_too_tall_for_either_side_shrinks_to_the_roomier_one() {
        let area = beside_cursor(space(Some((0, 10))), 30, 60, Side::Above);

        assert_eq!((area.y, area.height), (11, 28), "below has 28 rows, above 10");
    }

    #[test]
    fn a_panel_near_the_right_edge_moves_left_to_fit() {
        assert_eq!(beside_cursor(space(Some((90, 20))), 30, 5, Side::Below).x, 70);
    }

    #[test]
    fn a_panel_with_no_cursor_to_sit_by_takes_the_bottom_left() {
        assert_eq!(beside_cursor(space(None), 30, 5, Side::Above), Rect::new(0, 34, 30, 5));
    }

    #[test]
    fn a_panel_keeps_clear_of_one_already_up_when_the_other_side_holds_it() {
        let signature = [Rect::new(0, 30, 70, 3)];
        let space = FloatSpace { cursor: Some((0, 33)), beneath: &signature, ..space(None) };

        let completion = beside_cursor(space, 60, 12, Side::Below);

        assert_eq!(completion, Rect::new(0, 34, 60, 5), "below, shrunk, rather than over it");
    }

    #[test]
    fn a_panel_with_nowhere_clear_to_go_takes_its_own_side() {
        let signature = [Rect::new(0, 2, 70, 3)];
        let space = FloatSpace { cursor: Some((0, 1)), beneath: &signature, ..space(None) };

        assert_eq!(beside_cursor(space, 60, 12, Side::Below).y, 2, "one row above holds nothing");
    }

    #[test]
    fn a_panel_stays_inside_a_window_that_does_not_start_at_the_origin() {
        let space =
            FloatSpace { cursor: Some((12, 6)), full: Rect::new(10, 5, 50, 20), ..space(None) };

        let area = beside_cursor(space, 80, 5, Side::Above);

        assert_eq!(area, Rect::new(10, 7, 50, 5), "turned below, and no wider than the window");
    }

    #[test]
    fn an_empty_panel_takes_no_room() {
        assert_eq!(beside_cursor(space(Some((4, 9))), 30, 0, Side::Above).area(), 0);
    }
}
