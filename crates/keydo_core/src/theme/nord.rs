//! Sven Greb's Nord, <https://github.com/nordtheme/nord>, adapted from its Helix port.
//!
//! License: MIT (see `licenses/nord.LICENSE`).

use ratatui::style::Color;
use ratatui::style::Style;

use crate::theme::NORD;
use crate::theme::Theme;
use crate::theme::mix;
use crate::theme::ui;

struct Palette {
    nord0: Color,
    nord4: Color,
    nord9: Color,
    nord15: Color,
    nord13: Color,
    nord8: Color,
    nord7: Color,
    nord12: Color,
    nord6: Color,
    nord14: Color,
    nord3_bright: Color,
    nord1: Color,
    nord2: Color,
    nord3: Color,
    nord5: Color,
    nord11: Color,
    nord10: Color,
    logo_shadow: Color,
    logo_backdrop: Color,
}

const PALETTE: Palette = Palette {
    nord0: Color::from_u32(0x2e3440),
    nord4: Color::from_u32(0xd8dee9),
    nord9: Color::from_u32(0x81a1c1),
    nord15: Color::from_u32(0xb48ead),
    nord13: Color::from_u32(0xebcb8b),
    nord8: Color::from_u32(0x88c0d0),
    nord7: Color::from_u32(0x8fbcbb),
    nord12: Color::from_u32(0xd08770),
    nord6: Color::from_u32(0xeceff4),
    nord14: Color::from_u32(0xa3be8c),
    nord3_bright: Color::from_u32(0x616e88),
    nord1: Color::from_u32(0x3b4252),
    nord2: Color::from_u32(0x434c5e),
    nord3: Color::from_u32(0x4c566a),
    nord5: Color::from_u32(0xe5e9f0),
    nord11: Color::from_u32(0xbf616a),
    nord10: Color::from_u32(0x5e81ac),
    logo_shadow: Color::from_u32(0xbdc3ce),
    logo_backdrop: Color::from_u32(0x252a34),
};

pub(super) fn themes() -> [Theme; 1] {
    [theme(NORD, &PALETTE)]
}

fn theme(name: &str, c: &Palette) -> Theme {
    Theme::new(name)
        .with([
            (ui::BACKGROUND, Style::new().bg(c.nord0)),
            (ui::TEXT, Style::new().fg(c.nord4)),
            (ui::TEXT_MUTED, Style::new().fg(c.nord3_bright)),
            (ui::HEADING, Style::new().fg(c.nord4).bold()),
            (ui::POPUP, Style::new().fg(c.nord4).bg(c.nord1)),
            (ui::MENU_SELECTED, Style::new().fg(c.nord8).bg(c.nord2)),
            (ui::MENU_MATCH, Style::new().fg(c.nord9).bold()),
            (ui::BORDER, Style::new().fg(c.nord3_bright)),
            (ui::SCROLLBAR, Style::new().fg(c.nord4)),
            (ui::SIGNATURE_ACTIVE, Style::new().bold().underlined()),
            (ui::LINENR, Style::new().fg(c.nord3)),
            (ui::LINENR_SELECTED, Style::new().fg(c.nord5)),
            (ui::SELECTION, Style::new().bg(c.nord3)),
            (ui::SELECTION_PRIMARY, Style::new().bg(c.nord3)),
            (ui::CURSORLINE, Style::new().bg(c.nord1)),
            (ui::CURSOR_MATCH, Style::new().bg(c.nord3)),
            (ui::CURSOR_SECONDARY, Style::new().fg(c.nord4).reversed()),
            (ui::VIRTUAL_WHITESPACE, Style::new().fg(c.nord3)),
            (ui::VIRTUAL_INLAY_HINT, Style::new().fg(c.nord3).italic()),
            (ui::VIRTUAL_JUMP_LABEL, Style::new().fg(c.nord11).bold()),
            (ui::STATUSLINE, Style::new().fg(c.nord4).bg(c.nord1)),
            (ui::STATUSLINE_INACTIVE, Style::new().fg(c.nord8).bg(c.nord1)),
            (ui::STATUSLINE_MODE, Style::new().fg(c.nord1).bg(c.nord8).bold()),
            (ui::ERROR, Style::new().fg(c.nord11)),
            (ui::WARNING, Style::new().fg(c.nord13)),
            (ui::INFO, Style::new().fg(c.nord8)),
            (ui::HINT, Style::new().fg(c.nord10)),
            (ui::DIFF_PLUS, Style::new().fg(c.nord14)),
            (ui::DIFF_PLUS_LINE, Style::new().bg(mix(c.nord14, c.nord0, 18))),
            (ui::DIFF_MINUS, Style::new().fg(c.nord11)),
            (ui::DIFF_MINUS_LINE, Style::new().bg(mix(c.nord11, c.nord0, 18))),
            (ui::DIFF_DELTA, Style::new().fg(c.nord13)),
            (ui::DIFF_DELTA_LINE, Style::new().bg(mix(c.nord13, c.nord0, 7))),
            (ui::SPLASH_HEADER, Style::new().fg(c.nord4)),
            (ui::SPLASH_SHADOW, Style::new().fg(c.logo_shadow)),
            (ui::SPLASH_HIGHLIGHT, Style::new().fg(c.nord8)),
            (ui::SPLASH_BACKDROP, Style::new().bg(c.logo_backdrop)),
            (ui::SPLASH_POSITIVE, Style::new().fg(c.nord8).bold()),
        ])
        .with_modes([
            ("insert", Style::new().fg(c.nord1).bg(c.nord6).bold()),
            ("select", Style::new().fg(c.nord1).bg(c.nord7).bold()),
        ])
        .with_syntax([
            ("constant", Style::new().fg(c.nord4)),
            ("constant.builtin", Style::new().fg(c.nord9)),
            ("constant.builtin.character", Style::new().fg(c.nord15)),
            ("constant.character.escape", Style::new().fg(c.nord13)),
            ("constant.macro", Style::new().fg(c.nord9)),
            ("constant.numeric", Style::new().fg(c.nord15)),
            ("constructor", Style::new().fg(c.nord8)),
            ("function", Style::new().fg(c.nord8)),
            ("function.builtin", Style::new().fg(c.nord7)),
            ("function.macro", Style::new().fg(c.nord9)),
            ("function.special", Style::new().fg(c.nord9)),
            ("git.delta.moved", Style::new().fg(c.nord12)),
            ("keyword", Style::new().fg(c.nord9)),
            ("punctuation", Style::new().fg(c.nord6)),
            ("punctuation.special", Style::new().fg(c.nord9)),
            ("string", Style::new().fg(c.nord14)),
            ("string.escape", Style::new().fg(c.nord13)),
            ("string.regex", Style::new().fg(c.nord13)),
            ("string.special", Style::new().fg(c.nord13)),
            ("type", Style::new().fg(c.nord7)),
            ("variable", Style::new().fg(c.nord4)),
            ("variable.builtin", Style::new().fg(c.nord9)),
            ("variable.parameter", Style::new().fg(c.nord8)),
            ("attribute", Style::new().fg(c.nord9)),
            ("label", Style::new().fg(c.nord7)),
            ("namespace", Style::new().fg(c.nord4)),
            ("operator", Style::new().fg(c.nord9)),
            ("special", Style::new().fg(c.nord9)),
            ("tag", Style::new().fg(c.nord7)),
            ("comment", Style::new().fg(c.nord3_bright).italic()),
            ("markup.heading", Style::new().fg(c.nord8)),
            ("markup.list", Style::new().fg(c.nord9)),
            ("markup.bold", Style::new().bold()),
            ("markup.italic", Style::new().italic()),
            ("markup.strikethrough", Style::new().crossed_out()),
            ("markup.link.text", Style::new().fg(c.nord8)),
            ("markup.raw", Style::new().fg(c.nord7)),
            ("ui.text.directory", Style::new().fg(c.nord8)),
        ])
}
