//! Olaolu Olawuyi's Palenight, <https://github.com/whizkydee/vscode-palenight-theme>, adapted from its
//! Helix port.
//!
//! License: MIT (see `licenses/material_palenight.LICENSE`).

use ratatui::style::Color;
use ratatui::style::Style;

use crate::theme::MATERIAL_PALENIGHT;
use crate::theme::Theme;
use crate::theme::mix;
use crate::theme::ui;

struct Palette {
    bg: Color,
    text: Color,
    yellow: Color,
    blue: Color,
    green: Color,
    comment: Color,
    parameter: Color,
    orange: Color,
    cyan: Color,
    purple: Color,
    red: Color,
    boolean: Color,
    highlight: Color,
    active: Color,
    line_number: Color,
    white: Color,
    gray: Color,
    disabled: Color,
    error: Color,
    logo_shadow: Color,
}

const PALETTE: Palette = Palette {
    bg: Color::from_u32(0x292d3e),
    text: Color::from_u32(0xbfc7d5),
    yellow: Color::from_u32(0xffcb6b),
    blue: Color::from_u32(0x82aaff),
    green: Color::from_u32(0xc3e88d),
    comment: Color::from_u32(0x676e95),
    parameter: Color::from_u32(0x7986e7),
    orange: Color::from_u32(0xf78c6c),
    cyan: Color::from_u32(0x89ddff),
    purple: Color::from_u32(0xc792ea),
    red: Color::from_u32(0xf07178),
    boolean: Color::from_u32(0xff5874),
    highlight: Color::from_u32(0x444267),
    active: Color::from_u32(0x212433),
    line_number: Color::from_u32(0x4c5374),
    white: Color::from_u32(0xeeffff),
    gray: Color::from_u32(0x717cb4),
    disabled: Color::from_u32(0x515772),
    error: Color::from_u32(0xff5370),
    logo_shadow: Color::from_u32(0xa7afbd),
};

pub(super) fn themes() -> [Theme; 1] {
    [theme(MATERIAL_PALENIGHT, &PALETTE)]
}

fn theme(name: &str, c: &Palette) -> Theme {
    Theme::new(name)
        .with([
            (ui::BACKGROUND, Style::new().bg(c.bg)),
            (ui::TEXT, Style::new().fg(c.text)),
            (ui::TEXT_MUTED, Style::new().fg(c.comment)),
            (ui::HEADING, Style::new().fg(c.text).bold()),
            (ui::POPUP, Style::new().fg(c.text).bg(c.highlight)),
            (ui::MENU_SELECTED, Style::new().fg(c.text).bg(c.active)),
            (ui::MENU_MATCH, Style::new().fg(c.cyan).bold()),
            (ui::BORDER, Style::new().fg(c.comment)),
            (ui::SCROLLBAR, Style::new().fg(c.comment)),
            (ui::SIGNATURE_ACTIVE, Style::new().bold().underlined()),
            (ui::LINENR, Style::new().fg(c.line_number)),
            (ui::LINENR_SELECTED, Style::new().fg(c.white)),
            (ui::SELECTION, Style::new().bg(c.highlight)),
            (ui::SELECTION_PRIMARY, Style::new().bg(c.highlight)),
            (ui::CURSORLINE, Style::new().bg(c.active)),
            (ui::CURSOR_MATCH, Style::new().fg(c.blue).bold().underlined()),
            (ui::CURSOR_SECONDARY, Style::new().reversed()),
            (ui::VIRTUAL_WHITESPACE, Style::new().fg(c.gray)),
            (ui::VIRTUAL_INLAY_HINT, Style::new().fg(c.comment)),
            (ui::VIRTUAL_JUMP_LABEL, Style::new().fg(c.purple).bold()),
            (ui::STATUSLINE, Style::new().fg(c.text).bg(c.bg)),
            (ui::STATUSLINE_INACTIVE, Style::new().fg(c.disabled).bg(c.bg)),
            (ui::STATUSLINE_MODE, Style::new().fg(c.bg).bg(c.blue).bold()),
            (ui::ERROR, Style::new().fg(c.error)),
            (ui::WARNING, Style::new().fg(c.yellow)),
            (ui::INFO, Style::new().fg(c.blue)),
            (ui::HINT, Style::new().fg(c.purple)),
            (ui::DIFF_PLUS, Style::new().fg(c.green)),
            (ui::DIFF_PLUS_LINE, Style::new().bg(mix(c.green, c.bg, 18))),
            (ui::DIFF_MINUS, Style::new().fg(c.red)),
            (ui::DIFF_MINUS_LINE, Style::new().bg(mix(c.red, c.bg, 18))),
            (ui::DIFF_DELTA, Style::new().fg(c.blue)),
            (ui::DIFF_DELTA_LINE, Style::new().bg(mix(c.blue, c.bg, 7))),
            (ui::SPLASH_HEADER, Style::new().fg(c.text)),
            (ui::SPLASH_SHADOW, Style::new().fg(c.logo_shadow)),
            (ui::SPLASH_HIGHLIGHT, Style::new().fg(c.blue)),
            (ui::SPLASH_BACKDROP, Style::new().bg(c.active)),
            (ui::SPLASH_POSITIVE, Style::new().fg(c.blue).bold()),
        ])
        .with_modes([
            ("insert", Style::new().fg(c.bg).bg(c.green).bold()),
            ("select", Style::new().fg(c.bg).bg(c.purple).bold()),
        ])
        .with_syntax([
            ("type", Style::new().fg(c.yellow)),
            ("constructor", Style::new().fg(c.blue)),
            ("constant", Style::new().fg(c.blue)),
            ("string", Style::new().fg(c.green)),
            ("string.regexp", Style::new().fg(c.yellow)),
            ("string.special", Style::new().fg(c.blue)),
            ("comment", Style::new().fg(c.comment)),
            ("variable", Style::new().fg(c.text)),
            ("variable.parameter", Style::new().fg(c.parameter)),
            ("variable.builtin", Style::new().fg(c.yellow)),
            ("label", Style::new().fg(c.orange)),
            ("punctuation", Style::new().fg(c.cyan)),
            ("keyword", Style::new().fg(c.purple)),
            ("operator", Style::new().fg(c.cyan)),
            ("function", Style::new().fg(c.blue)),
            ("function.macro", Style::new().fg(c.cyan)),
            ("tag", Style::new().fg(c.red)),
            ("attribute", Style::new().fg(c.purple)),
            ("namespace", Style::new().fg(c.yellow)),
            ("special", Style::new().fg(c.cyan)),
            ("markup.heading.marker", Style::new().fg(c.cyan).bold()),
            ("markup.heading.1", Style::new().fg(c.cyan)),
            ("markup.heading.2", Style::new().fg(c.red)),
            ("markup.heading.3", Style::new().fg(c.green)),
            ("markup.heading.4", Style::new().fg(c.yellow)),
            ("markup.heading.5", Style::new().fg(c.blue)),
            ("markup.heading.6", Style::new().fg(c.orange)),
            ("markup.list", Style::new().fg(c.purple)),
            ("markup.bold", Style::new().bold()),
            ("markup.italic", Style::new().italic()),
            ("markup.strikethrough", Style::new().crossed_out()),
            ("markup.link.url", Style::new().fg(c.green).underlined()),
            ("markup.link.text", Style::new().fg(c.blue)),
            ("markup.raw", Style::new().fg(c.text)),
            ("constant.numeric", Style::new().fg(c.orange)),
            ("constant.builtin.boolean", Style::new().fg(c.boolean)),
            ("ui.text.directory", Style::new().fg(c.blue)),
        ])
}
