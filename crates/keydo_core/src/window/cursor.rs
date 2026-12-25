use crate::tui::widget::cursor::CursorStyle;

/// Metadata for rendering cursors on the client.
///
/// The client only draws the primary cursor, secondary cursors are drawn manually
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct CursorRenderInfo {
    pub primary: PrimaryCursor,
}

/// The `keydo` crate copies these fields into the cursor it sends, so add a new one there too.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct PrimaryCursor {
    pub position: (u16, u16),
    pub style: CursorStyle,
    pub blink: bool,
}

impl CursorRenderInfo {
    /// The cell the primary cursor is in.
    pub fn position(&self) -> ratatui::layout::Position {
        let (x, y) = self.primary.position;
        ratatui::layout::Position { x, y }
    }
}
