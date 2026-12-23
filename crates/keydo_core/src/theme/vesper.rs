//! Rauno Freiberg's Vesper, <https://github.com/raunofreiberg/vesper>, adapted from its Helix port.
//!
//! License: MIT (see `licenses/vesper.LICENSE`).

use ratatui::style::Color;
use ratatui::style::Style;

use crate::theme::Theme;
use crate::theme::VESPER;
use crate::theme::mix;
use crate::theme::ui;

struct Palette {
    black: Color,
    white: Color,
    beige: Color,
    gray: Color,
    comment: Color,
    bright_green: Color,
    dark_gray: Color,
    dim_gray: Color,
    bg_selection: Color,
    red: Color,
    logo_shadow: Color,
    logo_backdrop: Color,
}

const PALETTE: Palette = Palette {
    black: Color::from_u32(0x101010),
    white: Color::from_u32(0xffffff),
    beige: Color::from_u32(0xffc799),
    gray: Color::from_u32(0xa0a0a0),
    comment: Color::from_u32(0x8b8b8b),
    bright_green: Color::from_u32(0x99ffe4),
    dark_gray: Color::from_u32(0x1c1c1c),
    dim_gray: Color::from_u32(0x505050),
    bg_selection: Color::from_u32(0x666666),
    red: Color::from_u32(0xff8080),
    logo_shadow: Color::from_u32(0xd9d9d9),
    logo_backdrop: Color::from_u32(0x000000),
};

pub(super) fn themes() -> [Theme; 1] {
    [theme(VESPER, &PALETTE)]
}

fn theme(name: &str, c: &Palette) -> Theme {
    Theme::new(name)
        .with([
            (ui::BACKGROUND, Style::new().bg(c.black)),
            (ui::TEXT, Style::new().fg(c.white)),
            (ui::TEXT_MUTED, Style::new().fg(c.comment)),
            (ui::HEADING, Style::new().fg(c.white).bold()),
            (ui::POPUP, Style::new().fg(c.white).bg(c.dark_gray)),
            (ui::MENU_SELECTED, Style::new().bg(c.dim_gray)),
            (ui::MENU_MATCH, Style::new().fg(c.beige).bold()),
            (ui::BORDER, Style::new().fg(c.dim_gray)),
            (ui::SCROLLBAR, Style::new().fg(c.white)),
            (ui::SIGNATURE_ACTIVE, Style::new().bold().underlined()),
            (ui::LINENR, Style::new().fg(c.dim_gray)),
            (ui::LINENR_SELECTED, Style::new().fg(c.white)),
            (ui::SELECTION, Style::new().bg(c.bg_selection)),
            (ui::SELECTION_PRIMARY, Style::new().bg(c.bg_selection)),
            (ui::CURSORLINE, Style::new().bg(c.dark_gray)),
            (ui::CURSOR_MATCH, Style::new().fg(c.beige).bold().underlined()),
            (ui::CURSOR_SECONDARY, Style::new().fg(c.white).reversed()),
            (ui::VIRTUAL_WHITESPACE, Style::new().fg(c.dim_gray)),
            (ui::VIRTUAL_INLAY_HINT, Style::new().fg(c.gray).bg(c.dark_gray)),
            (ui::VIRTUAL_JUMP_LABEL, Style::new().fg(c.beige).bold().underlined()),
            (ui::STATUSLINE, Style::new().fg(c.white).bg(c.dark_gray)),
            (ui::STATUSLINE_INACTIVE, Style::new().fg(c.comment).bg(c.dark_gray)),
            (ui::STATUSLINE_MODE, Style::new().fg(c.black).bg(c.beige).bold()),
            (ui::ERROR, Style::new().fg(c.red)),
            (ui::WARNING, Style::new().fg(c.beige)),
            (ui::INFO, Style::new().fg(c.white)),
            (ui::HINT, Style::new().fg(c.gray)),
            (ui::DIFF_PLUS, Style::new().fg(c.bright_green)),
            (ui::DIFF_PLUS_LINE, Style::new().bg(mix(c.bright_green, c.black, 18))),
            (ui::DIFF_MINUS, Style::new().fg(c.red)),
            (ui::DIFF_MINUS_LINE, Style::new().bg(mix(c.red, c.black, 18))),
            (ui::DIFF_DELTA, Style::new().fg(c.beige)),
            (ui::DIFF_DELTA_LINE, Style::new().bg(mix(c.beige, c.black, 7))),
            (ui::SPLASH_HEADER, Style::new().fg(c.white)),
            (ui::SPLASH_SHADOW, Style::new().fg(c.logo_shadow)),
            (ui::SPLASH_HIGHLIGHT, Style::new().fg(c.beige)),
            (ui::SPLASH_BACKDROP, Style::new().bg(c.logo_backdrop)),
            (ui::SPLASH_POSITIVE, Style::new().fg(c.beige).bold()),
        ])
        .with_modes([
            ("insert", Style::new().fg(c.black).bg(c.bright_green).bold()),
            ("select", Style::new().fg(c.black).bg(c.red).bold()),
        ])
        .with_syntax([
            ("tag", Style::new().fg(c.beige)),
            ("type", Style::new().fg(c.beige)),
            ("label", Style::new().fg(c.beige)),
            ("operator", Style::new().fg(c.gray)),
            ("attribute", Style::new().fg(c.gray)),
            ("function", Style::new().fg(c.beige)),
            ("namespace", Style::new().fg(c.beige)),
            ("comment", Style::new().fg(c.comment)),
            ("constructor", Style::new().fg(c.beige)),
            ("constant", Style::new().fg(c.beige)),
            ("constant.character.escape", Style::new().fg(c.gray)),
            ("markup.bold", Style::new().bold()),
            ("markup.link", Style::new().fg(c.bright_green).underlined()),
            ("variable", Style::new().fg(c.white)),
            ("variable.builtin", Style::new().fg(c.gray)),
            ("variable.parameter", Style::new().italic()),
            ("markup.raw", Style::new().bg(c.white)),
            ("markup.heading", Style::new().bg(c.white)),
            ("string", Style::new().fg(c.bright_green)),
            ("string.regexp", Style::new().fg(c.gray)),
            ("string.special.path", Style::new().fg(c.gray)),
            ("string.special.url", Style::new().fg(c.white).underlined()),
            ("punctuation", Style::new().fg(c.gray)),
            ("punctuation.delimiter", Style::new().fg(c.white)),
            ("punctuation.special", Style::new().fg(c.bright_green)),
            ("keyword", Style::new().fg(c.gray)),
            ("keyword.operator", Style::new().fg(c.beige)),
            ("keyword.function", Style::new().fg(c.beige)),
            ("keyword.directive", Style::new().fg(c.beige)),
            ("keyword.storage.type", Style::new().fg(c.beige)),
            ("keyword.control.import", Style::new().fg(c.beige)),
            ("ui.text.directory", Style::new().fg(c.beige)),
        ])
}
