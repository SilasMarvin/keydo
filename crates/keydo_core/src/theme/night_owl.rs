//! Sarah Drasner's Night Owl, <https://github.com/sdras/night-owl-vscode-theme>, adapted from its
//! Helix port.
//!
//! License: MIT (see `licenses/night_owl.LICENSE`).

use ratatui::style::Color;
use ratatui::style::Style;

use crate::theme::NIGHT_OWL;
use crate::theme::Theme;
use crate::theme::mix;
use crate::theme::ui;

struct Palette {
    background: Color,
    foreground: Color,
    lime: Color,
    blue: Color,
    peach: Color,
    gold: Color,
    green: Color,
    slate: Color,
    pink: Color,
    red: Color,
    grey_e: Color,
    paleblue: Color,
    grey4: Color,
    background2: Color,
    selection: Color,
    white: Color,
    chosen: Color,
    grey7: Color,
    line_number: Color,
    line_number_active: Color,
    logo_shadow: Color,
    logo_backdrop: Color,
}

const PALETTE: Palette = Palette {
    background: Color::from_u32(0x011627),
    foreground: Color::from_u32(0xd6deeb),
    lime: Color::from_u32(0xc5e478),
    blue: Color::from_u32(0x82aaff),
    peach: Color::from_u32(0xf78c6c),
    gold: Color::from_u32(0xecc48d),
    green: Color::from_u32(0xaddb67),
    slate: Color::from_u32(0x637777),
    pink: Color::from_u32(0xc792ea),
    red: Color::from_u32(0xff5874),
    grey_e: Color::from_u32(0xeeeeee),
    paleblue: Color::from_u32(0x7fdbca),
    grey4: Color::from_u32(0x444444),
    background2: Color::from_u32(0x112630),
    selection: Color::from_u32(0x1d3b53),
    white: Color::from_u32(0xffffff),
    chosen: Color::from_u32(0x234d70),
    grey7: Color::from_u32(0x777777),
    line_number: Color::from_u32(0x4b6479),
    line_number_active: Color::from_u32(0xc5e4fd),
    logo_shadow: Color::from_u32(0xb6bdc8),
    logo_backdrop: Color::from_u32(0x000001),
};

pub(super) fn themes() -> [Theme; 1] {
    [theme(NIGHT_OWL, &PALETTE)]
}

fn theme(name: &str, c: &Palette) -> Theme {
    Theme::new(name)
        .with([
            (ui::BACKGROUND, Style::new().bg(c.background)),
            (ui::TEXT, Style::new().fg(c.foreground)),
            (ui::TEXT_MUTED, Style::new().fg(c.slate)),
            (ui::HEADING, Style::new().fg(c.foreground).bold()),
            (ui::POPUP, Style::new().fg(c.foreground).bg(c.background2)),
            (ui::MENU, Style::new().fg(c.foreground).bg(c.selection)),
            (ui::MENU_SELECTED, Style::new().fg(c.white).bg(c.chosen)),
            (ui::MENU_MATCH, Style::new().fg(c.grey_e).bold()),
            (ui::BORDER, Style::new().fg(c.grey7)),
            (ui::SCROLLBAR, Style::new().fg(c.line_number)),
            (ui::SIGNATURE_ACTIVE, Style::new().bold().underlined()),
            (ui::LINENR, Style::new().fg(c.line_number)),
            (ui::LINENR_SELECTED, Style::new().fg(c.line_number_active)),
            (ui::SELECTION, Style::new().bg(c.selection)),
            (ui::SELECTION_PRIMARY, Style::new().bg(c.selection)),
            (ui::CURSORLINE, Style::new().bg(c.background2)),
            (ui::CURSOR_MATCH, Style::new().bg(c.selection).underlined()),
            (ui::CURSOR_SECONDARY, Style::new().fg(c.background).bg(c.blue)),
            (ui::VIRTUAL_WHITESPACE, Style::new().fg(c.grey4)),
            (ui::VIRTUAL_INLAY_HINT, Style::new().fg(c.slate)),
            (ui::VIRTUAL_JUMP_LABEL, Style::new().fg(c.peach).bold().underlined()),
            (ui::STATUSLINE, Style::new().fg(c.grey_e).bg(c.background2)),
            (ui::STATUSLINE_INACTIVE, Style::new().fg(c.grey7).bg(c.background2)),
            (ui::STATUSLINE_MODE, Style::new().fg(c.background).bg(c.slate).bold()),
            (ui::ERROR, Style::new().fg(c.red)),
            (ui::WARNING, Style::new().fg(c.peach)),
            (ui::INFO, Style::new().fg(c.blue)),
            (ui::HINT, Style::new().fg(c.paleblue)),
            (ui::DIFF_PLUS, Style::new().fg(c.green)),
            (ui::DIFF_PLUS_LINE, Style::new().bg(mix(c.green, c.background, 18))),
            (ui::DIFF_MINUS, Style::new().fg(c.red)),
            (ui::DIFF_MINUS_LINE, Style::new().bg(mix(c.red, c.background, 18))),
            (ui::DIFF_DELTA, Style::new().fg(c.blue)),
            (ui::DIFF_DELTA_LINE, Style::new().bg(mix(c.blue, c.background, 7))),
            (ui::SPLASH_HEADER, Style::new().fg(c.foreground)),
            (ui::SPLASH_SHADOW, Style::new().fg(c.logo_shadow)),
            (ui::SPLASH_HIGHLIGHT, Style::new().fg(c.blue)),
            (ui::SPLASH_BACKDROP, Style::new().bg(c.logo_backdrop)),
            (ui::SPLASH_POSITIVE, Style::new().fg(c.blue).bold()),
        ])
        .with_modes([
            ("insert", Style::new().fg(c.background).bg(c.peach).bold()),
            ("select", Style::new().fg(c.background).bg(c.green).bold()),
        ])
        .with_syntax([
            ("type", Style::new().fg(c.lime)),
            ("constructor", Style::new().fg(c.blue)),
            ("constant", Style::new().fg(c.blue)),
            ("constant.character.escape", Style::new().fg(c.peach)),
            ("string", Style::new().fg(c.gold)),
            ("string.regexp", Style::new().fg(c.green)),
            ("string.special.url", Style::new().fg(c.gold).underlined()),
            ("comment", Style::new().fg(c.slate).italic()),
            ("comment.block.documentation", Style::new().fg(c.slate)),
            ("comment.line.documentation", Style::new().fg(c.slate)),
            ("variable", Style::new().fg(c.lime)),
            ("variable.builtin", Style::new().fg(c.lime).italic()),
            ("label", Style::new().fg(c.foreground)),
            ("punctuation", Style::new().fg(c.foreground)),
            ("punctuation.special", Style::new().fg(c.pink)),
            ("keyword", Style::new().fg(c.pink)),
            ("keyword.control.import", Style::new().fg(c.green).italic()),
            ("keyword.control.return", Style::new().fg(c.pink).italic()),
            ("keyword.control.exception", Style::new().fg(c.red)),
            ("operator", Style::new().fg(c.pink)),
            ("function", Style::new().fg(c.blue)),
            ("function.macro", Style::new().fg(c.peach)),
            ("function.special", Style::new().fg(c.pink)),
            ("tag", Style::new().fg(c.blue)),
            ("namespace", Style::new().fg(c.peach)),
            ("special", Style::new().fg(c.grey_e)),
            ("attribute", Style::new().fg(c.paleblue)),
            ("markup.heading", Style::new().fg(c.blue).bold()),
            ("markup.heading.marker", Style::new().fg(c.grey4).dim()),
            ("markup.heading.2", Style::new().fg(c.paleblue).bold()),
            ("markup.heading.3", Style::new().fg(c.green).bold()),
            ("markup.heading.4", Style::new().fg(c.pink).bold()),
            ("markup.heading.5", Style::new().fg(c.peach).bold()),
            ("markup.heading.6", Style::new().fg(c.slate).bold()),
            ("markup.list", Style::new().fg(c.pink)),
            ("markup.bold", Style::new().fg(c.foreground).bold()),
            ("markup.italic", Style::new().fg(c.foreground).italic()),
            ("markup.strikethrough", Style::new().fg(c.foreground).crossed_out()),
            ("markup.link", Style::new().fg(c.pink).underlined()),
            ("markup.link.url", Style::new().fg(c.slate).underlined()),
            ("markup.quote", Style::new().fg(c.green).italic()),
            ("markup.raw", Style::new().fg(c.gold).bg(c.background2)),
            ("diff.delta.moved", Style::new().fg(c.blue).italic()),
            ("constant.builtin.boolean", Style::new().fg(c.red)),
            ("constant.numeric", Style::new().fg(c.peach)),
            ("ui.text.directory", Style::new().fg(c.blue)),
        ])
}
