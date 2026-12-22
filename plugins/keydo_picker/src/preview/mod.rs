//! Preview module for the picker widget.

pub mod buffer;
pub mod file;

use keydo_core::plugin::deps::ratatui::text::Span;
use keydo_core::plugin::deps::ratatui::widgets::Block;
use keydo_core::plugin::deps::ratatui::widgets::Borders;
use keydo_core::theme::Theme;
use keydo_core::theme::scope;

/// The border a preview is drawn in.
fn frame(theme: &Theme) -> Block<'static> {
    Block::default()
        .borders(Borders::ALL)
        .border_style(theme.get(scope::UI_BORDER))
        .title(Span::styled("Preview", theme.heading()))
}
