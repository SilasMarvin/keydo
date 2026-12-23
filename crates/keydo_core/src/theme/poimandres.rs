//! Paul Henschel's Poimandres, <https://github.com/drcmda/poimandres-theme>, adapted from its Helix
//! port.
//!
//! License: MIT (see `licenses/poimandres.LICENSE`).

use ratatui::style::Color;
use ratatui::style::Style;

use crate::theme::POIMANDRES;
use crate::theme::Theme;
use crate::theme::mix;
use crate::theme::ui;

struct Palette {
    bg: Color,
    gray: Color,
    desaturated_blue: Color,
    lower_mint: Color,
    bright_mint: Color,
    light_blue: Color,
    off_white: Color,
    gray_c0: Color,
    comment: Color,
    hot_red: Color,
    bluish_gray_brighter: Color,
    popup_bg: Color,
    selection: Color,
    darker_gray_50: Color,
    focus: Color,
    cursorline_bg: Color,
    darker_gray_b0: Color,
    virtual_indent_guide: Color,
    bright_yellow: Color,
    logo_shadow: Color,
    logo_backdrop: Color,
}

const PALETTE: Palette = Palette {
    bg: Color::from_u32(0x1b1e28),
    gray: Color::from_u32(0xa6accd),
    desaturated_blue: Color::from_u32(0x91b4d5),
    lower_mint: Color::from_u32(0x5fb3a1),
    bright_mint: Color::from_u32(0x5de4c7),
    light_blue: Color::from_u32(0xadd7ff),
    off_white: Color::from_u32(0xe4f0fb),
    gray_c0: Color::from_u32(0x8489a4),
    comment: Color::from_u32(0x5a5f79),
    hot_red: Color::from_u32(0xd0679d),
    bluish_gray_brighter: Color::from_u32(0x7390aa),
    popup_bg: Color::from_u32(0x20232d),
    selection: Color::from_u32(0x30354a),
    darker_gray_50: Color::from_u32(0x404559),
    focus: Color::from_u32(0x303340),
    cursorline_bg: Color::from_u32(0x242837),
    darker_gray_b0: Color::from_u32(0x6c7494),
    virtual_indent_guide: Color::from_u32(0x303442),
    bright_yellow: Color::from_u32(0xfffac2),
    logo_shadow: Color::from_u32(0x8d92ae),
    logo_backdrop: Color::from_u32(0x000000),
};

pub(super) fn themes() -> [Theme; 1] {
    [theme(POIMANDRES, &PALETTE)]
}

fn theme(name: &str, c: &Palette) -> Theme {
    Theme::new(name)
        .with([
            (ui::BACKGROUND, Style::new().bg(c.bg)),
            (ui::TEXT, Style::new().fg(c.gray)),
            (ui::TEXT_MUTED, Style::new().fg(c.comment)),
            (ui::HEADING, Style::new().fg(c.gray).bold()),
            (ui::POPUP, Style::new().fg(c.gray).bg(c.popup_bg)),
            (ui::MENU, Style::new().fg(c.off_white).bg(c.bg)),
            (ui::MENU_SELECTED, Style::new().fg(c.gray).bg(c.selection)),
            (ui::MENU_MATCH, Style::new().fg(c.desaturated_blue).bold()),
            (ui::BORDER, Style::new().fg(c.gray)),
            (ui::SCROLLBAR, Style::new().fg(c.gray)),
            (ui::SIGNATURE_ACTIVE, Style::new().bold().underlined()),
            (ui::LINENR, Style::new().fg(c.darker_gray_50)),
            (ui::LINENR_SELECTED, Style::new().fg(c.off_white)),
            (ui::SELECTION, Style::new().bg(c.focus)),
            (ui::SELECTION_PRIMARY, Style::new().bg(c.selection)),
            (ui::CURSORLINE, Style::new().bg(c.cursorline_bg)),
            (ui::CURSOR_MATCH, Style::new().bg(c.focus)),
            (ui::CURSOR_SECONDARY, Style::new().fg(c.bg).bg(c.gray)),
            (ui::VIRTUAL_WHITESPACE, Style::new().fg(c.darker_gray_b0)),
            (ui::VIRTUAL_INDENT_GUIDE, Style::new().fg(c.virtual_indent_guide)),
            (ui::VIRTUAL_INLAY_HINT, Style::new().fg(c.comment)),
            (ui::VIRTUAL_JUMP_LABEL, Style::new().fg(c.bright_yellow).bold().underlined()),
            (ui::STATUSLINE, Style::new().fg(c.off_white).bg(c.selection)),
            (ui::STATUSLINE_INACTIVE, Style::new().fg(c.light_blue).bg(c.bg)),
            (ui::STATUSLINE_MODE, Style::new().fg(c.bg).bg(c.light_blue).bold()),
            (ui::ERROR, Style::new().fg(c.hot_red)),
            (ui::WARNING, Style::new().fg(c.bright_yellow)),
            (ui::INFO, Style::new().fg(c.light_blue)),
            (ui::HINT, Style::new().fg(c.lower_mint)),
            (ui::DIFF_PLUS, Style::new().fg(c.lower_mint)),
            (ui::DIFF_PLUS_LINE, Style::new().bg(mix(c.lower_mint, c.bg, 18))),
            (ui::DIFF_MINUS, Style::new().fg(c.hot_red)),
            (ui::DIFF_MINUS_LINE, Style::new().bg(mix(c.hot_red, c.bg, 18))),
            (ui::DIFF_DELTA, Style::new().fg(c.light_blue)),
            (ui::DIFF_DELTA_LINE, Style::new().bg(mix(c.light_blue, c.bg, 7))),
            (ui::SPLASH_HEADER, Style::new().fg(c.gray)),
            (ui::SPLASH_SHADOW, Style::new().fg(c.logo_shadow)),
            (ui::SPLASH_HIGHLIGHT, Style::new().fg(c.light_blue)),
            (ui::SPLASH_BACKDROP, Style::new().bg(c.logo_backdrop)),
            (ui::SPLASH_POSITIVE, Style::new().fg(c.light_blue).bold()),
        ])
        .with_modes([
            ("insert", Style::new().fg(c.bg).bg(c.bright_mint).bold()),
            ("select", Style::new().fg(c.bg).bg(c.hot_red).bold()),
        ])
        .with_syntax([
            ("attribute", Style::new().fg(c.desaturated_blue).italic()),
            ("keyword", Style::new().fg(c.gray)),
            ("keyword.storage.type", Style::new().fg(c.desaturated_blue)),
            ("keyword.storage.modifier", Style::new().fg(c.lower_mint)),
            ("keyword.other", Style::new().fg(c.bright_mint)),
            ("keyword.operator", Style::new().fg(c.desaturated_blue)),
            ("namespace", Style::new().fg(c.light_blue)),
            ("punctuation", Style::new().fg(c.gray)),
            ("punctuation.bracket", Style::new().fg(c.desaturated_blue)),
            ("operator", Style::new().fg(c.desaturated_blue)),
            ("special", Style::new().fg(c.desaturated_blue)),
            ("variable", Style::new().fg(c.off_white)),
            ("variable.builtin", Style::new().fg(c.light_blue).italic()),
            ("type", Style::new().fg(c.gray_c0)),
            ("type.builtin", Style::new().fg(c.desaturated_blue)),
            ("constructor", Style::new().fg(c.light_blue)),
            ("function", Style::new().fg(c.light_blue)),
            ("tag", Style::new().fg(c.bright_mint)),
            ("comment", Style::new().fg(c.comment).italic()),
            ("constant", Style::new().fg(c.bright_mint)),
            ("constant.character.escape", Style::new().fg(c.off_white)),
            ("constant.builtin", Style::new().fg(c.hot_red)),
            ("label", Style::new().fg(c.gray_c0)),
            ("string", Style::new().fg(c.bright_mint)),
            ("markup.heading", Style::new().fg(c.bright_mint)),
            ("markup.bold", Style::new().fg(c.bluish_gray_brighter).bold()),
            ("markup.italic", Style::new().fg(c.bluish_gray_brighter).italic()),
            ("markup.strikethrough", Style::new().italic().crossed_out()),
            ("markup.link.url", Style::new().fg(c.light_blue).underlined()),
            ("markup.link.text", Style::new().fg(c.light_blue).underlined()),
            ("markup.raw", Style::new().fg(c.light_blue)),
            ("keyword.control.import", Style::new().fg(c.bright_mint)),
            ("keyword.control.return", Style::new().fg(c.bright_mint)),
            ("ui.text.directory", Style::new().fg(c.light_blue)),
        ])
}
