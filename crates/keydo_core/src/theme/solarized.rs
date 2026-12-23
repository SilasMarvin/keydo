//! Ethan Schoonover's Solarized, <https://github.com/altercation/solarized>, adapted from its Helix
//! ports.
//!
//! License: MIT (see `licenses/solarized.LICENSE`).

use ratatui::style::Color;
use ratatui::style::Style;

use crate::theme::SOLARIZED_DARK;
use crate::theme::SOLARIZED_LIGHT;
use crate::theme::Theme;
use crate::theme::mix;
use crate::theme::ui;

struct Palette {
    base03: Color,
    base0: Color,
    violet: Color,
    green: Color,
    orange: Color,
    cyan: Color,
    yellow: Color,
    blue: Color,
    magenta: Color,
    base01: Color,
    red: Color,
    base02: Color,
    base2: Color,
    base3: Color,
    base0175: Color,
    base015: Color,
    cursor_match: Color,
    cursor_match_bg: Color,
    base1: Color,
    logo: Color,
    logo_shadow: Color,
    logo_light: Color,
    logo_backdrop: Color,
    greeting: Color,
}

const DARK: Palette = Palette {
    base03: Color::from_u32(0x002b36),
    base0: Color::from_u32(0x839496),
    violet: Color::from_u32(0x6c71c4),
    green: Color::from_u32(0x859900),
    orange: Color::from_u32(0xcb4b16),
    cyan: Color::from_u32(0x2aa198),
    yellow: Color::from_u32(0xb58900),
    blue: Color::from_u32(0x268bd2),
    magenta: Color::from_u32(0xd33682),
    base01: Color::from_u32(0x586e75),
    red: Color::from_u32(0xdc322f),
    base02: Color::from_u32(0x073642),
    base2: Color::from_u32(0xeee8d5),
    base3: Color::from_u32(0xfdf6e3),
    base0175: Color::from_u32(0x16404b),
    base015: Color::from_u32(0x2c4f59),
    cursor_match: Color::from_u32(0x002b36),
    cursor_match_bg: Color::from_u32(0x657b83),
    base1: Color::from_u32(0x93a1a1),
    logo: Color::from_u32(0xfdf6e3),
    logo_shadow: Color::from_u32(0xd7d6c7),
    logo_light: Color::from_u32(0x92c1db),
    logo_backdrop: Color::from_u32(0x001e26),
    greeting: Color::from_u32(0x268bd2),
};

const LIGHT: Palette = Palette {
    base03: Color::from_u32(0xfdf6e3),
    base0: Color::from_u32(0x657b83),
    violet: Color::from_u32(0x6c71c4),
    green: Color::from_u32(0x859900),
    orange: Color::from_u32(0xcb4b16),
    cyan: Color::from_u32(0x2aa198),
    yellow: Color::from_u32(0xb58900),
    blue: Color::from_u32(0x268bd2),
    magenta: Color::from_u32(0xd33682),
    base01: Color::from_u32(0x93a1a1),
    red: Color::from_u32(0xdc322f),
    base02: Color::from_u32(0xeee8d5),
    base2: Color::from_u32(0x073642),
    base3: Color::from_u32(0x002b36),
    base0175: Color::from_u32(0xdddbcc),
    base015: Color::from_u32(0xc5c8bd),
    cursor_match: Color::from_u32(0xeee8d5),
    cursor_match_bg: Color::from_u32(0xc5c8bd),
    base1: Color::from_u32(0x586e75),
    logo: Color::from_u32(0xfdf6e3),
    logo_shadow: Color::from_u32(0xd7d8c9),
    logo_light: Color::from_u32(0x92c1db),
    logo_backdrop: Color::from_u32(0x002b36),
    greeting: Color::from_u32(0x002b36),
};

pub(super) fn themes() -> [Theme; 2] {
    [theme(SOLARIZED_DARK, &DARK), theme(SOLARIZED_LIGHT, &LIGHT)]
}

fn theme(name: &str, c: &Palette) -> Theme {
    Theme::new(name)
        .with([
            (ui::BACKGROUND, Style::new().bg(c.base03)),
            (ui::TEXT, Style::new().fg(c.base0)),
            (ui::TEXT_MUTED, Style::new().fg(c.base01)),
            (ui::HEADING, Style::new().fg(c.base0).bold()),
            (ui::POPUP, Style::new().fg(c.base0).bg(c.base02)),
            (ui::MENU_SELECTED, Style::new().fg(c.base02).bg(c.base2)),
            (ui::MENU_MATCH, Style::new().fg(c.orange).bold()),
            (ui::BORDER, Style::new().fg(c.base3)),
            (ui::SCROLLBAR, Style::new().fg(c.base0)),
            (ui::SIGNATURE_ACTIVE, Style::new().bold().underlined()),
            (ui::GUTTER, Style::new().bg(c.base02)),
            (ui::LINENR, Style::new().fg(c.base0)),
            (ui::LINENR_SELECTED, Style::new().fg(c.blue).bold()),
            (ui::SELECTION, Style::new().bg(c.base0175)),
            (ui::SELECTION_PRIMARY, Style::new().bg(c.base015)),
            (ui::CURSORLINE, Style::new().bg(c.base02)),
            (ui::CURSOR_MATCH, Style::new().fg(c.cursor_match).bg(c.cursor_match_bg)),
            (ui::CURSOR_SECONDARY, Style::new().fg(c.base02).bg(c.cyan)),
            (ui::VIRTUAL_WHITESPACE, Style::new().fg(c.base01)),
            (ui::VIRTUAL_INDENT_GUIDE, Style::new().fg(c.base02)),
            (ui::VIRTUAL_INLAY_HINT, Style::new().fg(c.base01).italic()),
            (ui::VIRTUAL_JUMP_LABEL, Style::new().fg(c.red).bold()),
            (ui::STATUSLINE, Style::new().fg(c.base03).bg(c.base0)),
            (ui::STATUSLINE_INACTIVE, Style::new().fg(c.base1).bg(c.base01)),
            (ui::STATUSLINE_MODE, Style::new().fg(c.base03).bg(c.blue).bold()),
            (ui::ERROR, Style::new().fg(c.red)),
            (ui::WARNING, Style::new().fg(c.orange)),
            (ui::INFO, Style::new().fg(c.blue)),
            (ui::HINT, Style::new().fg(c.base01)),
            (ui::DIFF_PLUS, Style::new().fg(c.green)),
            (ui::DIFF_PLUS_LINE, Style::new().bg(mix(c.green, c.base03, 18))),
            (ui::DIFF_MINUS, Style::new().fg(c.red)),
            (ui::DIFF_MINUS_LINE, Style::new().bg(mix(c.red, c.base03, 18))),
            (ui::DIFF_DELTA, Style::new().fg(c.yellow)),
            (ui::DIFF_DELTA_LINE, Style::new().bg(mix(c.yellow, c.base03, 7))),
            (ui::SPLASH_HEADER, Style::new().fg(c.logo)),
            (ui::SPLASH_SHADOW, Style::new().fg(c.logo_shadow)),
            (ui::SPLASH_HIGHLIGHT, Style::new().fg(c.logo_light)),
            (ui::SPLASH_BACKDROP, Style::new().bg(c.logo_backdrop)),
            (ui::SPLASH_POSITIVE, Style::new().fg(c.greeting).bold()),
        ])
        .with_modes([
            ("insert", Style::new().fg(c.base03).bg(c.green).bold()),
            ("select", Style::new().fg(c.base03).bg(c.yellow).bold()),
        ])
        .with_syntax([
            ("attribute", Style::new().fg(c.violet)),
            ("keyword", Style::new().fg(c.green)),
            ("keyword.directive", Style::new().fg(c.orange)),
            ("namespace", Style::new().fg(c.violet)),
            ("operator", Style::new().fg(c.green)),
            ("special", Style::new().fg(c.orange)),
            ("variable.builtin", Style::new().fg(c.cyan).bold()),
            ("type", Style::new().fg(c.yellow)),
            ("type.builtin", Style::new().fg(c.yellow).bold()),
            ("constructor", Style::new().fg(c.blue)),
            ("function", Style::new().fg(c.blue)),
            ("function.macro", Style::new().fg(c.magenta)),
            ("function.builtin", Style::new().fg(c.blue).bold()),
            ("function.special", Style::new().fg(c.magenta)),
            ("comment", Style::new().fg(c.base01)),
            ("string", Style::new().fg(c.cyan)),
            ("constant", Style::new().fg(c.cyan)),
            ("constant.builtin", Style::new().fg(c.cyan).bold()),
            ("constant.character.escape", Style::new().fg(c.red).bold()),
            ("label", Style::new().fg(c.green)),
            ("tag", Style::new().fg(c.magenta)),
            ("markup.heading", Style::new().fg(c.blue)),
            ("markup.list", Style::new().fg(c.red)),
            ("markup.bold", Style::new().fg(c.yellow).bold()),
            ("markup.italic", Style::new().fg(c.magenta).italic()),
            ("markup.strikethrough", Style::new().crossed_out()),
            ("markup.link.url", Style::new().fg(c.yellow).underlined()),
            ("markup.link.text", Style::new().fg(c.red)),
            ("markup.quote", Style::new().fg(c.cyan)),
            ("markup.raw", Style::new().fg(c.green)),
            ("ui.text.directory", Style::new().fg(c.blue)),
        ])
}
