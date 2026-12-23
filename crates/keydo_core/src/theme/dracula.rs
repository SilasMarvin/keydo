//! Dracula, <https://github.com/dracula/dracula-theme>, adapted from its Helix port.
//!
//! License: MIT (see `licenses/dracula.LICENSE`).

use ratatui::style::Color;
use ratatui::style::Style;

use crate::theme::DRACULA;
use crate::theme::Theme;
use crate::theme::mix;
use crate::theme::ui;

struct Palette {
    background: Color,
    foreground: Color,
    green: Color,
    comment: Color,
    purple: Color,
    cyan: Color,
    pink: Color,
    orange: Color,
    yellow: Color,
    red: Color,
    black: Color,
    current_line: Color,
    cursorline: Color,
    grey: Color,
    whitespace: Color,
    indent: Color,
    darker: Color,
    logo_shadow: Color,
}

const PALETTE: Palette = Palette {
    background: Color::from_u32(0x282a36),
    foreground: Color::from_u32(0xf8f8f2),
    green: Color::from_u32(0x50fa7b),
    comment: Color::from_u32(0x6272a4),
    purple: Color::from_u32(0xbd93f9),
    cyan: Color::from_u32(0x8be9fd),
    pink: Color::from_u32(0xff79c6),
    orange: Color::from_u32(0xffb86c),
    yellow: Color::from_u32(0xf1fa8c),
    red: Color::from_u32(0xff5555),
    black: Color::from_u32(0x191a21),
    current_line: Color::from_u32(0x44475a),
    cursorline: Color::from_u32(0x343746),
    grey: Color::from_u32(0x666771),
    whitespace: Color::from_u32(0x586693),
    indent: Color::from_u32(0x56596a),
    darker: Color::from_u32(0x21222c),
    logo_shadow: Color::from_u32(0xd7d7d3),
};

pub(super) fn themes() -> [Theme; 1] {
    [theme(DRACULA, &PALETTE)]
}

fn theme(name: &str, c: &Palette) -> Theme {
    Theme::new(name)
        .with([
            (ui::BACKGROUND, Style::new().bg(c.background)),
            (ui::TEXT, Style::new().fg(c.foreground)),
            (ui::TEXT_MUTED, Style::new().fg(c.comment)),
            (ui::HEADING, Style::new().fg(c.foreground).bold()),
            (ui::POPUP, Style::new().fg(c.foreground).bg(c.black)),
            (ui::MENU, Style::new().fg(c.foreground).bg(c.current_line)),
            (ui::MENU_SELECTED, Style::new().fg(c.foreground).bg(c.cursorline).dim()),
            (ui::MENU_MATCH, Style::new().fg(c.pink).bold()),
            (ui::BORDER, Style::new().fg(c.foreground)),
            (ui::SCROLLBAR, Style::new().fg(c.foreground)),
            (ui::SIGNATURE_ACTIVE, Style::new().bold().underlined()),
            (ui::LINENR, Style::new().fg(c.comment)),
            (ui::LINENR_SELECTED, Style::new().fg(c.foreground)),
            (ui::SELECTION, Style::new().bg(c.current_line)),
            (ui::SELECTION_PRIMARY, Style::new().bg(c.current_line)),
            (ui::CURSORLINE, Style::new().bg(c.cursorline)),
            (ui::CURSOR_MATCH, Style::new().fg(c.foreground).bg(c.grey)),
            (ui::CURSOR_SECONDARY, Style::new().fg(c.background).bg(c.purple).dim()),
            (ui::VIRTUAL_WHITESPACE, Style::new().fg(c.whitespace)),
            (ui::VIRTUAL_INDENT_GUIDE, Style::new().fg(c.indent)),
            (ui::VIRTUAL_INLAY_HINT, Style::new().fg(c.cyan)),
            (ui::VIRTUAL_JUMP_LABEL, Style::new().fg(c.pink).bold()),
            (ui::STATUSLINE, Style::new().fg(c.foreground).bg(c.darker)),
            (ui::STATUSLINE_INACTIVE, Style::new().fg(c.comment).bg(c.darker)),
            (ui::STATUSLINE_MODE, Style::new().fg(c.black).bg(c.purple).bold()),
            (ui::ERROR, Style::new().fg(c.red)),
            (ui::WARNING, Style::new().fg(c.yellow)),
            (ui::INFO, Style::new().fg(c.cyan)),
            (ui::HINT, Style::new().fg(c.purple)),
            (ui::DIFF_PLUS, Style::new().fg(c.green)),
            (ui::DIFF_PLUS_LINE, Style::new().bg(mix(c.green, c.background, 18))),
            (ui::DIFF_MINUS, Style::new().fg(c.red)),
            (ui::DIFF_MINUS_LINE, Style::new().bg(mix(c.red, c.background, 18))),
            (ui::DIFF_DELTA, Style::new().fg(c.orange)),
            (ui::DIFF_DELTA_LINE, Style::new().bg(mix(c.orange, c.background, 7))),
            (ui::SPLASH_HEADER, Style::new().fg(c.foreground)),
            (ui::SPLASH_SHADOW, Style::new().fg(c.logo_shadow)),
            (ui::SPLASH_HIGHLIGHT, Style::new().fg(c.pink)),
            (ui::SPLASH_BACKDROP, Style::new().bg(c.black)),
            (ui::SPLASH_POSITIVE, Style::new().fg(c.pink).bold()),
        ])
        .with_modes([
            ("insert", Style::new().fg(c.black).bg(c.green).bold()),
            ("select", Style::new().fg(c.black).bg(c.cyan).bold()),
        ])
        .with_syntax([
            ("annotation", Style::new().fg(c.foreground)),
            ("attribute", Style::new().fg(c.green).italic()),
            ("comment", Style::new().fg(c.comment)),
            ("constant", Style::new().fg(c.purple)),
            ("constant.character", Style::new().fg(c.cyan)),
            ("constant.character.escape", Style::new().fg(c.pink)),
            ("constructor", Style::new().fg(c.purple)),
            ("definition", Style::new().underline_color(c.cyan).underlined()),
            ("function", Style::new().fg(c.green)),
            ("function.macro", Style::new().fg(c.purple)),
            ("keyword", Style::new().fg(c.pink)),
            ("keyword.control.exception", Style::new().fg(c.purple)),
            ("keyword.directive", Style::new().fg(c.green)),
            ("keyword.storage.type", Style::new().fg(c.cyan).italic()),
            ("label", Style::new().fg(c.cyan)),
            ("markup.bold", Style::new().fg(c.orange).bold()),
            ("markup.heading", Style::new().fg(c.purple).bold()),
            ("markup.italic", Style::new().fg(c.yellow).italic()),
            ("markup.link.text", Style::new().fg(c.pink)),
            ("markup.link.url", Style::new().fg(c.cyan)),
            ("markup.list", Style::new().fg(c.cyan)),
            ("markup.quote", Style::new().fg(c.yellow).italic()),
            ("markup.raw", Style::new().fg(c.foreground)),
            ("markup.strikethrough", Style::new().crossed_out()),
            ("punctuation", Style::new().fg(c.foreground)),
            ("punctuation.special", Style::new().fg(c.pink)),
            ("special", Style::new().fg(c.pink)),
            ("string", Style::new().fg(c.yellow)),
            ("string.regexp", Style::new().fg(c.red)),
            ("string.special", Style::new().fg(c.orange)),
            ("tag", Style::new().fg(c.pink)),
            ("tag.attribute", Style::new().fg(c.purple)),
            ("tag.delimiter", Style::new().fg(c.foreground)),
            ("type", Style::new().fg(c.cyan).italic()),
            ("type.builtin", Style::new().fg(c.cyan)),
            ("type.enum.variant", Style::new().fg(c.foreground).italic()),
            ("variable", Style::new().fg(c.foreground)),
            ("variable.builtin", Style::new().fg(c.purple).italic()),
            ("variable.parameter", Style::new().fg(c.orange).italic()),
            ("ui.text.directory", Style::new().fg(c.cyan)),
        ])
}
