//! Sainnhe Park's Sonokai, <https://github.com/sainnhe/sonokai>, adapted from its Helix port.
//!
//! License: MIT (see `licenses/sonokai.LICENSE`).

use ratatui::style::Color;
use ratatui::style::Style;

use crate::theme::SONOKAI;
use crate::theme::Theme;
use crate::theme::ui;

struct Palette {
    bg0: Color,
    fg: Color,
    blue: Color,
    purple: Color,
    orange: Color,
    yellow: Color,
    grey: Color,
    red: Color,
    green: Color,
    bg2: Color,
    bg4: Color,
    bg5: Color,
    bg1: Color,
    grey_dim: Color,
    bg3: Color,
    diff_green: Color,
    diff_red: Color,
    diff_blue: Color,
    logo_shadow: Color,
    logo_light: Color,
    logo_backdrop: Color,
}

const PALETTE: Palette = Palette {
    bg0: Color::from_u32(0x2c2e34),
    fg: Color::from_u32(0xe2e2e3),
    blue: Color::from_u32(0x76cce0),
    purple: Color::from_u32(0xb39df3),
    orange: Color::from_u32(0xf39660),
    yellow: Color::from_u32(0xe7c664),
    grey: Color::from_u32(0x7f8490),
    red: Color::from_u32(0xfc5d7c),
    green: Color::from_u32(0x9ed072),
    bg2: Color::from_u32(0x363944),
    bg4: Color::from_u32(0x414550),
    bg5: Color::from_u32(0x444852),
    bg1: Color::from_u32(0x33353f),
    grey_dim: Color::from_u32(0x595f6f),
    bg3: Color::from_u32(0x3b3e48),
    diff_green: Color::from_u32(0x394634),
    diff_red: Color::from_u32(0x55393d),
    diff_blue: Color::from_u32(0x354157),
    logo_shadow: Color::from_u32(0xc5c5c7),
    logo_light: Color::from_u32(0xefa0b0),
    logo_backdrop: Color::from_u32(0x222327),
};

pub(super) fn themes() -> [Theme; 1] {
    [theme(SONOKAI, &PALETTE)]
}

fn theme(name: &str, c: &Palette) -> Theme {
    Theme::new(name)
        .with([
            (ui::BACKGROUND, Style::new().bg(c.bg0)),
            (ui::TEXT, Style::new().fg(c.fg)),
            (ui::TEXT_MUTED, Style::new().fg(c.grey)),
            (ui::HEADING, Style::new().fg(c.fg).bold()),
            (ui::POPUP, Style::new().fg(c.fg).bg(c.bg2)),
            (ui::MENU_SELECTED, Style::new().fg(c.fg).bg(c.bg4)),
            (ui::MENU_MATCH, Style::new().fg(c.orange).bold()),
            (ui::BORDER, Style::new().fg(c.grey)),
            (ui::SCROLLBAR, Style::new().fg(c.grey)),
            (ui::SIGNATURE_ACTIVE, Style::new().bold().underlined()),
            (ui::LINENR, Style::new().fg(c.grey)),
            (ui::LINENR_SELECTED, Style::new().fg(c.fg)),
            (ui::SELECTION, Style::new().bg(c.bg5)),
            (ui::SELECTION_PRIMARY, Style::new().bg(c.bg4)),
            (ui::CURSORLINE, Style::new().bg(c.bg1)),
            (ui::CURSOR_MATCH, Style::new().bg(c.bg4)),
            (ui::CURSOR_SECONDARY, Style::new().reversed()),
            (ui::VIRTUAL_WHITESPACE, Style::new().fg(c.bg4)),
            (ui::VIRTUAL_INLAY_HINT, Style::new().fg(c.grey_dim)),
            (ui::VIRTUAL_JUMP_LABEL, Style::new().fg(c.yellow).bold().underlined()),
            (ui::STATUSLINE, Style::new().fg(c.fg).bg(c.bg3)),
            (ui::STATUSLINE_INACTIVE, Style::new().fg(c.grey).bg(c.bg1)),
            (ui::STATUSLINE_MODE, Style::new().fg(c.bg0).bg(c.blue).bold()),
            (ui::ERROR, Style::new().fg(c.red)),
            (ui::WARNING, Style::new().fg(c.yellow)),
            (ui::INFO, Style::new().fg(c.green)),
            (ui::HINT, Style::new().fg(c.blue)),
            (ui::DIFF_PLUS, Style::new().fg(c.green)),
            (ui::DIFF_PLUS_LINE, Style::new().bg(c.diff_green)),
            (ui::DIFF_MINUS, Style::new().fg(c.red)),
            (ui::DIFF_MINUS_LINE, Style::new().bg(c.diff_red)),
            (ui::DIFF_DELTA, Style::new().fg(c.blue)),
            (ui::DIFF_DELTA_LINE, Style::new().bg(c.diff_blue)),
            (ui::SPLASH_HEADER, Style::new().fg(c.fg)),
            (ui::SPLASH_SHADOW, Style::new().fg(c.logo_shadow)),
            (ui::SPLASH_HIGHLIGHT, Style::new().fg(c.logo_light)),
            (ui::SPLASH_BACKDROP, Style::new().bg(c.logo_backdrop)),
            (ui::SPLASH_POSITIVE, Style::new().fg(c.red).bold()),
        ])
        .with_modes([
            ("insert", Style::new().fg(c.bg0).bg(c.green).bold()),
            ("select", Style::new().fg(c.bg0).bg(c.purple).bold()),
        ])
        .with_syntax([
            ("type", Style::new().fg(c.blue)),
            ("constant", Style::new().fg(c.fg)),
            ("constant.builtin", Style::new().fg(c.purple)),
            ("constant.numeric", Style::new().fg(c.purple)),
            ("constant.character.escape", Style::new().fg(c.orange)),
            ("string", Style::new().fg(c.yellow)),
            ("comment", Style::new().fg(c.grey)),
            ("variable", Style::new().fg(c.fg)),
            ("variable.builtin", Style::new().fg(c.purple)),
            ("variable.other.member", Style::new().fg(c.orange)),
            ("label", Style::new().fg(c.red)),
            ("punctuation", Style::new().fg(c.grey)),
            ("punctuation.special", Style::new().fg(c.yellow)),
            ("keyword", Style::new().fg(c.red)),
            ("operator", Style::new().fg(c.red)),
            ("function", Style::new().fg(c.green)),
            ("tag", Style::new().fg(c.yellow)),
            ("namespace", Style::new().fg(c.blue)),
            ("attribute", Style::new().fg(c.purple)),
            ("constructor", Style::new().fg(c.green)),
            ("special", Style::new().fg(c.orange)),
            ("markup.heading.marker", Style::new().fg(c.grey)),
            ("markup.heading.1", Style::new().fg(c.red).bold()),
            ("markup.heading.2", Style::new().fg(c.orange).bold()),
            ("markup.heading.3", Style::new().fg(c.yellow).bold()),
            ("markup.heading.4", Style::new().fg(c.green).bold()),
            ("markup.heading.5", Style::new().fg(c.blue).bold()),
            ("markup.heading.6", Style::new().fg(c.fg).bold()),
            ("markup.list", Style::new().fg(c.red)),
            ("markup.bold", Style::new().bold()),
            ("markup.italic", Style::new().italic()),
            ("markup.strikethrough", Style::new().crossed_out()),
            ("markup.link.url", Style::new().fg(c.blue).underlined()),
            ("markup.link.text", Style::new().fg(c.purple)),
            ("markup.quote", Style::new().fg(c.grey)),
            ("markup.raw", Style::new().fg(c.green)),
            ("ui.text.directory", Style::new().fg(c.green)),
        ])
}
