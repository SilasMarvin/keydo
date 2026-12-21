//! Preview module for the picker widget.

pub mod buffer;
pub mod file;

use keydo_core::plugin::deps::ratatui::widgets::Block;
use keydo_core::plugin::deps::ratatui::widgets::Borders;

/// The border a preview is drawn in.
fn frame() -> Block<'static> {
    Block::default().borders(Borders::ALL).title("Preview")
}
