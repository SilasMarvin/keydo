//! Atom's One Dark and One Light, <https://github.com/atom/one-dark-syntax>. The styles are adapted
//! from One Dark's Helix port.
//!
//! License: MIT (see `licenses/one.LICENSE`).

use ratatui::style::Color;
use ratatui::style::Style;

use crate::theme::ONE_DARK;
use crate::theme::ONE_LIGHT;
use crate::theme::Theme;
use crate::theme::mix;
use crate::theme::ui;

struct Palette {
    background: Color,
    text: Color,
    red: Color,
    yellow: Color,
    comment: Color,
    cyan: Color,
    orange: Color,
    blue: Color,
    purple: Color,
    green: Color,
    popup: Color,
    chosen: Color,
    gutter: Color,
    linenr: Color,
    selection: Color,
    cursorline: Color,
    guide: Color,
    logo: Color,
    logo_shadow: Color,
    logo_light: Color,
    logo_backdrop: Color,
    insert_mode: Color,
}

const DARK: Palette = Palette {
    background: Color::from_u32(0x282c34),
    text: Color::from_u32(0xabb2bf),
    red: Color::from_u32(0xe06c75),
    yellow: Color::from_u32(0xe5c07b),
    comment: Color::from_u32(0x5c6370),
    cyan: Color::from_u32(0x56b6c2),
    orange: Color::from_u32(0xd19a66),
    blue: Color::from_u32(0x61afef),
    purple: Color::from_u32(0xc678dd),
    green: Color::from_u32(0x98c379),
    popup: Color::from_u32(0x3e4452),
    chosen: Color::from_u32(0x2c313a),
    gutter: Color::from_u32(0x5c6370),
    linenr: Color::from_u32(0x4b5263),
    selection: Color::from_u32(0x3e4451),
    cursorline: Color::from_u32(0x2c323c),
    guide: Color::from_u32(0x3b4048),
    logo: Color::from_u32(0xfafafa),
    logo_shadow: Color::from_u32(0xd9d9db),
    logo_light: Color::from_u32(0x61afef),
    logo_backdrop: Color::from_u32(0x1e2128),
    insert_mode: Color::from_u32(0x2c323c),
};

const LIGHT: Palette = Palette {
    background: Color::from_u32(0xfafafa),
    text: Color::from_u32(0x383a42),
    red: Color::from_u32(0xe45649),
    yellow: Color::from_u32(0xc18401),
    comment: Color::from_u32(0xa0a1a7),
    cyan: Color::from_u32(0x0184bc),
    orange: Color::from_u32(0x986801),
    blue: Color::from_u32(0x4078f2),
    purple: Color::from_u32(0xa626a4),
    green: Color::from_u32(0x50a14f),
    popup: Color::from_u32(0xeaeaeb),
    chosen: Color::from_u32(0xd3d3d5),
    gutter: Color::from_u32(0x9e9e9e),
    linenr: Color::from_u32(0x9e9e9e),
    selection: Color::from_u32(0xe5e5e6),
    cursorline: Color::from_u32(0xf0f0f1),
    guide: Color::from_u32(0xd3d3d5),
    logo: Color::from_u32(0xfafafa),
    logo_shadow: Color::from_u32(0xdbdbdc),
    logo_light: Color::from_u32(0xaed5f5),
    logo_backdrop: Color::from_u32(0x282c34),
    insert_mode: Color::from_u32(0x383a42),
};

pub(super) fn themes() -> [Theme; 2] {
    [theme(ONE_DARK, &DARK), theme(ONE_LIGHT, &LIGHT)]
}

fn theme(name: &str, c: &Palette) -> Theme {
    Theme::new(name)
        .with([
            (ui::BACKGROUND, Style::new().bg(c.background)),
            (ui::TEXT, Style::new().fg(c.text)),
            (ui::TEXT_MUTED, Style::new().fg(c.comment)),
            (ui::HEADING, Style::new().fg(c.text).bold()),
            (ui::POPUP, Style::new().fg(c.text).bg(c.popup)),
            (ui::MENU_SELECTED, Style::new().bg(c.chosen)),
            (ui::MENU_MATCH, Style::new().fg(c.blue).bold()),
            (ui::BORDER, Style::new().fg(c.gutter)),
            (ui::SCROLLBAR, Style::new().fg(c.text)),
            (ui::SIGNATURE_ACTIVE, Style::new().bold().underlined()),
            (ui::LINENR, Style::new().fg(c.linenr)),
            (ui::LINENR_SELECTED, Style::new().fg(c.text)),
            (ui::SELECTION, Style::new().bg(c.selection)),
            (ui::SELECTION_PRIMARY, Style::new().bg(c.selection)),
            (ui::CURSORLINE, Style::new().bg(c.cursorline)),
            (ui::CURSOR_MATCH, Style::new().fg(c.blue).underlined()),
            (ui::CURSOR_SECONDARY, Style::new().fg(c.text).reversed()),
            (ui::VIRTUAL_WHITESPACE, Style::new().fg(c.comment)),
            (ui::VIRTUAL_INDENT_GUIDE, Style::new().fg(c.guide)),
            (ui::VIRTUAL_INLAY_HINT, Style::new().fg(c.comment)),
            (ui::VIRTUAL_JUMP_LABEL, Style::new().fg(c.red).bold()),
            (ui::STATUSLINE, Style::new().fg(c.text).bg(c.cursorline)),
            (ui::STATUSLINE_INACTIVE, Style::new().fg(c.comment).bg(c.cursorline)),
            (ui::STATUSLINE_MODE, Style::new().fg(c.cursorline).bg(c.blue).bold()),
            (ui::ERROR, Style::new().fg(c.red)),
            (ui::WARNING, Style::new().fg(c.yellow)),
            (ui::INFO, Style::new().fg(c.blue)),
            (ui::HINT, Style::new().fg(c.green)),
            (ui::DIFF_PLUS, Style::new().fg(c.green)),
            (ui::DIFF_PLUS_LINE, Style::new().bg(mix(c.green, c.background, 18))),
            (ui::DIFF_MINUS, Style::new().fg(c.red)),
            (ui::DIFF_MINUS_LINE, Style::new().bg(mix(c.red, c.background, 18))),
            (ui::DIFF_DELTA, Style::new().fg(c.orange)),
            (ui::DIFF_DELTA_LINE, Style::new().bg(mix(c.orange, c.background, 7))),
            (ui::SPLASH_HEADER, Style::new().fg(c.logo)),
            (ui::SPLASH_SHADOW, Style::new().fg(c.logo_shadow)),
            (ui::SPLASH_HIGHLIGHT, Style::new().fg(c.logo_light)),
            (ui::SPLASH_BACKDROP, Style::new().bg(c.logo_backdrop)),
            (ui::SPLASH_POSITIVE, Style::new().fg(c.blue).bold()),
        ])
        .with_modes([
            ("insert", Style::new().fg(c.insert_mode).bg(c.green).bold()),
            ("select", Style::new().fg(c.cursorline).bg(c.purple).bold()),
        ])
        .with_syntax([
            ("tag", Style::new().fg(c.red)),
            ("attribute", Style::new().fg(c.yellow)),
            ("comment", Style::new().fg(c.comment).italic()),
            ("constant", Style::new().fg(c.cyan)),
            ("constant.numeric", Style::new().fg(c.orange)),
            ("constant.builtin", Style::new().fg(c.orange)),
            ("constant.character.escape", Style::new().fg(c.orange)),
            ("constructor", Style::new().fg(c.blue)),
            ("function", Style::new().fg(c.blue)),
            ("function.macro", Style::new().fg(c.purple)),
            ("keyword", Style::new().fg(c.red)),
            ("keyword.control", Style::new().fg(c.purple)),
            ("keyword.control.import", Style::new().fg(c.red)),
            ("keyword.directive", Style::new().fg(c.purple)),
            ("keyword.storage", Style::new().fg(c.purple)),
            ("label", Style::new().fg(c.purple)),
            ("namespace", Style::new().fg(c.blue)),
            ("operator", Style::new().fg(c.purple)),
            ("keyword.operator", Style::new().fg(c.purple)),
            ("special", Style::new().fg(c.blue)),
            ("string", Style::new().fg(c.green)),
            ("type", Style::new().fg(c.yellow)),
            ("variable", Style::new().fg(c.text)),
            ("variable.builtin", Style::new().fg(c.blue)),
            ("variable.parameter", Style::new().fg(c.red)),
            ("variable.other.member", Style::new().fg(c.red)),
            ("punctuation", Style::new().fg(c.text)),
            ("punctuation.special", Style::new().fg(c.purple)),
            ("markup.heading", Style::new().fg(c.red)),
            ("markup.raw.inline", Style::new().fg(c.green)),
            ("markup.bold", Style::new().fg(c.orange).bold()),
            ("markup.italic", Style::new().fg(c.purple).italic()),
            ("markup.strikethrough", Style::new().crossed_out()),
            ("markup.list", Style::new().fg(c.red)),
            ("markup.quote", Style::new().fg(c.yellow)),
            ("markup.link.url", Style::new().fg(c.cyan).underlined()),
            ("markup.link.text", Style::new().fg(c.purple)),
            ("ui.text.directory", Style::new().fg(c.blue)),
        ])
}
