//! Sainnhe Park's Gruvbox Material, <https://github.com/sainnhe/gruvbox-material>, adapted from its
//! Helix port.
//!
//! License: MIT (see `licenses/gruvbox_material.LICENSE`).

use ratatui::style::Color;
use ratatui::style::Style;

use crate::theme::GRUVBOX_MATERIAL_DARK;
use crate::theme::Theme;
use crate::theme::mix;
use crate::theme::ui;

struct Palette {
    bg0: Color,
    fg0: Color,
    green: Color,
    grey1: Color,
    purple: Color,
    red: Color,
    orange: Color,
    yellow: Color,
    blue: Color,
    aqua: Color,
    fg1: Color,
    bg2: Color,
    bg1: Color,
    grey0: Color,
    bg3: Color,
    grey2: Color,
    logo_shadow: Color,
    logo_backdrop: Color,
}

const PALETTE: Palette = Palette {
    bg0: Color::from_u32(0x282828),
    fg0: Color::from_u32(0xd4be98),
    green: Color::from_u32(0xa9b665),
    grey1: Color::from_u32(0x928374),
    purple: Color::from_u32(0xd3869b),
    red: Color::from_u32(0xea6962),
    orange: Color::from_u32(0xe78a4e),
    yellow: Color::from_u32(0xd8a657),
    blue: Color::from_u32(0x7daea3),
    aqua: Color::from_u32(0x89b482),
    fg1: Color::from_u32(0xddc7a1),
    bg2: Color::from_u32(0x45403d),
    bg1: Color::from_u32(0x32302f),
    grey0: Color::from_u32(0x7c6f64),
    bg3: Color::from_u32(0x5a524c),
    grey2: Color::from_u32(0xa89984),
    logo_shadow: Color::from_u32(0xb8a685),
    logo_backdrop: Color::from_u32(0x1c1c1c),
};

pub(super) fn themes() -> [Theme; 1] {
    [theme(GRUVBOX_MATERIAL_DARK, &PALETTE)]
}

fn theme(name: &str, c: &Palette) -> Theme {
    Theme::new(name)
        .with([
            (ui::BACKGROUND, Style::new().bg(c.bg0)),
            (ui::TEXT, Style::new().fg(c.fg0)),
            (ui::TEXT_MUTED, Style::new().fg(c.grey1)),
            (ui::HEADING, Style::new().fg(c.fg0).bold()),
            (ui::POPUP, Style::new().fg(c.fg1).bg(c.bg2)),
            (ui::MENU_SELECTED, Style::new().fg(c.fg0).bg(c.bg1)),
            (ui::MENU_MATCH, Style::new().fg(c.green).bold()),
            (ui::BORDER, Style::new().fg(c.grey1)),
            (ui::SCROLLBAR, Style::new().fg(c.grey0)),
            (ui::SIGNATURE_ACTIVE, Style::new().bold().underlined()),
            (ui::LINENR, Style::new().fg(c.bg3)),
            (ui::LINENR_SELECTED, Style::new().fg(c.grey1)),
            (ui::SELECTION, Style::new().bg(c.bg2)),
            (ui::SELECTION_PRIMARY, Style::new().bg(c.bg2)),
            (ui::CURSORLINE, Style::new().bg(c.bg1)),
            (ui::CURSOR_MATCH, Style::new().bg(c.bg2)),
            (ui::CURSOR_SECONDARY, Style::new().fg(c.bg0).bg(c.grey1)),
            (ui::VIRTUAL_WHITESPACE, Style::new().fg(c.grey0)),
            (ui::VIRTUAL_INDENT_GUIDE, Style::new().fg(c.bg3)),
            (ui::VIRTUAL_INLAY_HINT, Style::new().fg(c.grey0)),
            (ui::VIRTUAL_JUMP_LABEL, Style::new().fg(c.grey2)),
            (ui::STATUSLINE, Style::new().fg(c.fg1).bg(c.bg1)),
            (ui::STATUSLINE_INACTIVE, Style::new().fg(c.grey1).bg(c.bg1)),
            (ui::STATUSLINE_MODE, Style::new().fg(c.bg0).bg(c.grey2).bold()),
            (ui::ERROR, Style::new().fg(c.red)),
            (ui::WARNING, Style::new().fg(c.yellow)),
            (ui::INFO, Style::new().fg(c.blue)),
            (ui::HINT, Style::new().fg(c.green)),
            (ui::DIFF_PLUS, Style::new().fg(c.green)),
            (ui::DIFF_PLUS_LINE, Style::new().bg(mix(c.green, c.bg0, 18))),
            (ui::DIFF_MINUS, Style::new().fg(c.red)),
            (ui::DIFF_MINUS_LINE, Style::new().bg(mix(c.red, c.bg0, 18))),
            (ui::DIFF_DELTA, Style::new().fg(c.blue)),
            (ui::DIFF_DELTA_LINE, Style::new().bg(mix(c.blue, c.bg0, 7))),
            (ui::SPLASH_HEADER, Style::new().fg(c.fg0)),
            (ui::SPLASH_SHADOW, Style::new().fg(c.logo_shadow)),
            (ui::SPLASH_HIGHLIGHT, Style::new().fg(c.orange)),
            (ui::SPLASH_BACKDROP, Style::new().bg(c.logo_backdrop)),
            (ui::SPLASH_POSITIVE, Style::new().fg(c.orange).bold()),
        ])
        .with_modes([
            ("insert", Style::new().fg(c.bg0).bg(c.green).bold()),
            ("select", Style::new().fg(c.bg0).bg(c.red).bold()),
        ])
        .with_syntax([
            ("attribute", Style::new().fg(c.green)),
            ("comment", Style::new().fg(c.grey1).italic()),
            ("constant", Style::new().fg(c.fg0)),
            ("constant.builtin", Style::new().fg(c.purple)),
            ("constant.character.escape", Style::new().fg(c.green)),
            ("constant.numeric", Style::new().fg(c.purple)),
            ("constructor", Style::new().fg(c.green)),
            ("function", Style::new().fg(c.green)),
            ("keyword", Style::new().fg(c.red)),
            ("keyword.directive", Style::new().fg(c.purple)),
            ("keyword.operator", Style::new().fg(c.orange)),
            ("label", Style::new().fg(c.red)),
            ("namespace", Style::new().fg(c.yellow)),
            ("operator", Style::new().fg(c.orange)),
            ("punctuation", Style::new().fg(c.grey1)),
            ("punctuation.bracket", Style::new().fg(c.fg0)),
            ("punctuation.special", Style::new().fg(c.blue)),
            ("special", Style::new().fg(c.green)),
            ("string", Style::new().fg(c.aqua)),
            ("string.regexp", Style::new().fg(c.green)),
            ("string.special.path", Style::new().fg(c.yellow)),
            ("string.special.symbol", Style::new().fg(c.fg0)),
            ("string.special.url", Style::new().fg(c.fg0).underlined()),
            ("tag", Style::new().fg(c.orange)),
            ("type", Style::new().fg(c.yellow)),
            ("type.enum.variant", Style::new().fg(c.purple)),
            ("variable", Style::new().fg(c.fg0)),
            ("variable.builtin", Style::new().fg(c.purple)),
            ("variable.other.member", Style::new().fg(c.blue)),
            ("markup.heading.1", Style::new().fg(c.red)),
            ("markup.heading.2", Style::new().fg(c.orange)),
            ("markup.heading.3", Style::new().fg(c.yellow)),
            ("markup.heading.4", Style::new().fg(c.green)),
            ("markup.heading.5", Style::new().fg(c.blue)),
            ("markup.heading.6", Style::new().fg(c.purple)),
            ("markup.bold", Style::new().fg(c.fg0).bold()),
            ("markup.italic", Style::new().fg(c.fg0).italic()),
            ("markup.strikethrough", Style::new().fg(c.fg0).crossed_out()),
            ("markup.link.label", Style::new().fg(c.blue)),
            ("markup.link.text", Style::new().fg(c.yellow)),
            ("markup.link.url", Style::new().fg(c.blue).underlined()),
            ("markup.list", Style::new().fg(c.blue)),
            ("markup.list.checked", Style::new().fg(c.green)),
            ("markup.list.unchecked", Style::new().fg(c.grey1)),
            ("markup.quote", Style::new().fg(c.grey1)),
            ("markup.raw", Style::new().fg(c.green)),
            ("ui.text.directory", Style::new().fg(c.blue)),
        ])
}
