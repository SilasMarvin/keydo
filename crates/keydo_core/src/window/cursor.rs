/// Metadata for rendering cursors on the client.
///
/// The client only draws the primary cursor, secondary cursors are drawn manually
use serde::Deserialize;
use serde::Serialize;

use crate::tui::widget::cursor::CursorStyle;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[non_exhaustive]
pub struct CursorRenderInfo {
    pub primary: PrimaryCursor,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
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
