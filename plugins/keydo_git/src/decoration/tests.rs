use keydo_core::plugin::deps::ratatui::style::Color;

use super::*;

#[test]
fn a_line_is_tinted_without_repainting_its_text() {
    let tint = Color::Rgb(1, 2, 3);
    let mut theme = Theme::default();
    theme.set(ui::DIFF_PLUS_LINE, Style::new().fg(Color::Green).bg(tint));

    assert_eq!(line_tint(&theme, ui::DIFF_PLUS_LINE), Style::new().bg(tint));
    assert_eq!(line_tint(&theme, ui::DIFF_DELTA_LINE), Style::new());
}
