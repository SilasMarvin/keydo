/// Metadata for rendering cursors on the client.
///
/// TODO: Decide whether to include all cursors (primary + extras) here, and how to
///       represent colors when/if the client takes over painting instead of the server.
use serde::Deserialize;
/// Metadata for rendering cursors on the client.
///
/// TODO: Decide whether to include all cursors (primary + extras) here, and how to
///       represent colors when/if the client takes over painting instead of the server.
use serde::Serialize;

use crate::tui::widget::cursor::CursorStyle;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CursorRenderInfo {
    pub primary: PrimaryCursor,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PrimaryCursor {
    pub position: (u16, u16),
    pub style: CursorStyle,
    pub blink: bool,
}
