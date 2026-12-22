//! Adapted from NNB's Base16 theme for Helix. It uses only the terminal's own sixteen colors.

use ratatui::style::Color;
use ratatui::style::Style;

use crate::theme::TERMINAL;
use crate::theme::Theme;
use crate::theme::ui;

pub(super) fn theme() -> Theme {
    Theme::new(TERMINAL)
        .with([
            (ui::MENU_SELECTED, Style::new().reversed()),
            (ui::GUTTER, Style::new().bg(Color::Black)),
            (ui::LINENR, Style::new().fg(Color::Gray).bg(Color::Black)),
            (ui::LINENR_SELECTED, Style::new().fg(Color::White).bg(Color::Black).bold()),
            (ui::SELECTION, Style::new().fg(Color::Black).bg(Color::Blue)),
            (ui::SELECTION_PRIMARY, Style::new().fg(Color::White).bg(Color::Blue)),
            (ui::TEXT_MUTED, Style::new().fg(Color::DarkGray)),
            (ui::BORDER, Style::new().fg(Color::DarkGray)),
            (ui::HEADING, Style::new().fg(Color::Reset).bold()),
            (ui::SCROLLBAR, Style::new().fg(Color::Gray)),
            (ui::MENU_MATCH, Style::new().bold().underlined()),
            (ui::SIGNATURE_ACTIVE, Style::new().bold().underlined()),
            (ui::SPLASH_SHADOW, Style::new().fg(Color::Gray)),
            (ui::SPLASH_HEADER, Style::new().fg(Color::Magenta)),
            (ui::SPLASH_HIGHLIGHT, Style::new().fg(Color::White)),
            (ui::SPLASH_POSITIVE, Style::new().fg(Color::Green)),
            (ui::STATUSLINE, Style::new().fg(Color::Black).bg(Color::White)),
            (ui::STATUSLINE_INACTIVE, Style::new().fg(Color::DarkGray).bg(Color::White)),
            (ui::CURSOR_MATCH, Style::new().fg(Color::Yellow).underlined()),
            (ui::CURSOR_SECONDARY, Style::new().fg(Color::White).reversed()),
            (ui::STATUSLINE_MODE, Style::new().fg(Color::Black).bg(Color::Magenta)),
            (ui::VIRTUAL_INDENT_GUIDE, Style::new().fg(Color::DarkGray).italic()),
            (ui::VIRTUAL_WHITESPACE, Style::new().fg(Color::DarkGray)),
            (ui::VIRTUAL_INLAY_HINT, Style::new().fg(Color::DarkGray).italic()),
            (ui::VIRTUAL_JUMP_LABEL, Style::new().fg(Color::Blue).bold().underlined()),
            (ui::DIFF_PLUS, Style::new().fg(Color::Green)),
            (ui::DIFF_DELTA, Style::new().fg(Color::Yellow)),
            (ui::DIFF_MINUS, Style::new().fg(Color::Red)),
            (ui::DIAGNOSTIC_ERROR, Style::new().underline_color(Color::Red).underlined()),
            (ui::DIAGNOSTIC_WARNING, Style::new().underline_color(Color::Yellow).underlined()),
            (ui::DIAGNOSTIC_INFO, Style::new().underline_color(Color::Blue).underlined()),
            (ui::DIAGNOSTIC_HINT, Style::new().underline_color(Color::Cyan).underlined()),
            (ui::INFO, Style::new().fg(Color::Blue)),
            (ui::HINT, Style::new().fg(Color::Cyan)),
            (ui::WARNING, Style::new().fg(Color::Yellow)),
            (ui::ERROR, Style::new().fg(Color::Red)),
        ])
        .with_modes([
            ("insert", Style::new().fg(Color::Black).bg(Color::Green)),
            ("select", Style::new().fg(Color::Black).bg(Color::Blue)),
        ])
        .with_syntax([
            ("comment", Style::new().fg(Color::DarkGray)),
            ("variable", Style::new().fg(Color::Red)),
            ("constant.numeric", Style::new().fg(Color::Yellow)),
            ("constant", Style::new().fg(Color::Yellow)),
            ("attribute", Style::new().fg(Color::Yellow)),
            ("type", Style::new().fg(Color::Yellow)),
            ("string", Style::new().fg(Color::Green)),
            ("variable.other.member", Style::new().fg(Color::Green)),
            ("constant.character.escape", Style::new().fg(Color::Cyan)),
            ("function", Style::new().fg(Color::Blue)),
            ("constructor", Style::new().fg(Color::Blue)),
            ("special", Style::new().fg(Color::Blue)),
            ("keyword", Style::new().fg(Color::Magenta)),
            ("label", Style::new().fg(Color::Magenta)),
            ("namespace", Style::new().fg(Color::Magenta)),
            ("markup.heading", Style::new().fg(Color::Blue)),
            ("markup.list", Style::new().fg(Color::Red)),
            ("markup.bold", Style::new().fg(Color::Yellow).bold()),
            ("markup.italic", Style::new().fg(Color::Magenta).italic()),
            ("markup.strikethrough", Style::new().crossed_out()),
            ("markup.link.url", Style::new().fg(Color::Yellow).underlined()),
            ("markup.link.text", Style::new().fg(Color::Red)),
            ("markup.link.label", Style::new().fg(Color::Cyan)),
            ("markup.quote", Style::new().fg(Color::Cyan)),
            ("markup.raw", Style::new().fg(Color::Green)),
        ])
}
