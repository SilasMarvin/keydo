//! Where the panels about the cursor are drawn.
//!
//! Hover, the signature of the call being typed, and the completion list all sit in the same
//! place and are sized the same way. Beside the cursor rather than at it: a floating widget is
//! given the whole frame and nothing else, so there is no cursor position to anchor to.

use keydo_core::plugin::deps::ratatui::layout::Rect;

/// Clear of the status line.
pub(crate) const BOTTOM_MARGIN: u16 = 1;

/// The bottom-left corner of `full`, `height` tall and no wider than `width`.
///
/// A zero height is a panel with nothing to say, and draws nowhere.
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

/// How tall a bordered panel of `rows` is, clear of the status line and never taller than the
/// frame.
pub(crate) fn bordered_height(full: Rect, rows: u16) -> u16 {
    if rows == 0 {
        return 0;
    }
    rows.saturating_add(2).min(full.height.saturating_sub(BOTTOM_MARGIN))
}

/// The width a bordered panel of `width` has to write in.
pub(crate) fn inner_width(full: Rect, width: u16) -> u16 {
    width.min(full.width).saturating_sub(2)
}
