//! Steph Ango's Flexoki, <https://github.com/kepano/flexoki>, adapted from its Helix ports.
//!
//! License: MIT (see `licenses/flexoki.LICENSE`).

use ratatui::style::Color;
use ratatui::style::Style;

use crate::theme::FLEXOKI_DARK;
use crate::theme::FLEXOKI_LIGHT;
use crate::theme::Theme;
use crate::theme::mix;
use crate::theme::ui;

struct Palette {
    bg: Color,
    tx: Color,
    ye: Color,
    gr: Color,
    pu: Color,
    cy: Color,
    or: Color,
    tx_3: Color,
    ma: Color,
    bl: Color,
    tx_2: Color,
    re: Color,
    bg_2: Color,
    ui: Color,
    ui_2: Color,
    logo: Color,
    logo_shadow: Color,
    logo_light: Color,
    logo_backdrop: Color,
}

const DARK: Palette = Palette {
    bg: Color::from_u32(0x100f0f),
    tx: Color::from_u32(0xcecdc3),
    ye: Color::from_u32(0xd0a215),
    gr: Color::from_u32(0x879a39),
    pu: Color::from_u32(0x8b7ec8),
    cy: Color::from_u32(0x3aa99f),
    or: Color::from_u32(0xda702c),
    tx_3: Color::from_u32(0x575653),
    ma: Color::from_u32(0xce5d97),
    bl: Color::from_u32(0x4385be),
    tx_2: Color::from_u32(0x878580),
    re: Color::from_u32(0xd14d41),
    bg_2: Color::from_u32(0x1c1b1a),
    ui: Color::from_u32(0x282726),
    ui_2: Color::from_u32(0x343331),
    logo: Color::from_u32(0xcecdc3),
    logo_shadow: Color::from_u32(0xb4b3aa),
    logo_light: Color::from_u32(0xd49f78),
    logo_backdrop: Color::from_u32(0x21201f),
};

const LIGHT: Palette = Palette {
    bg: Color::from_u32(0xfffcf0),
    tx: Color::from_u32(0x100f0f),
    ye: Color::from_u32(0xad8301),
    gr: Color::from_u32(0x66800b),
    pu: Color::from_u32(0x5e409d),
    cy: Color::from_u32(0x24837b),
    or: Color::from_u32(0xbc5215),
    tx_3: Color::from_u32(0xb7b5ac),
    ma: Color::from_u32(0xa02f6f),
    bl: Color::from_u32(0x205ea6),
    tx_2: Color::from_u32(0x6f6e69),
    re: Color::from_u32(0xaf3029),
    bg_2: Color::from_u32(0xf2f0e5),
    ui: Color::from_u32(0xe6e4d9),
    ui_2: Color::from_u32(0xdad8ce),
    logo: Color::from_u32(0xcecdc3),
    logo_shadow: Color::from_u32(0xb2b1a8),
    logo_light: Color::from_u32(0xd49f78),
    logo_backdrop: Color::from_u32(0x100f0f),
};

pub(super) fn themes() -> [Theme; 2] {
    [theme(FLEXOKI_DARK, &DARK), theme(FLEXOKI_LIGHT, &LIGHT)]
}

fn theme(name: &str, c: &Palette) -> Theme {
    Theme::new(name)
        .with([
            (ui::BACKGROUND, Style::new().bg(c.bg)),
            (ui::TEXT, Style::new().fg(c.tx)),
            (ui::TEXT_MUTED, Style::new().fg(c.tx_3)),
            (ui::HEADING, Style::new().fg(c.tx).bold()),
            (ui::POPUP, Style::new().fg(c.tx).bg(c.bg_2)),
            (ui::MENU, Style::new().fg(c.tx).bg(c.bg)),
            (ui::MENU_SELECTED, Style::new().fg(c.tx).bg(c.ui)),
            (ui::MENU_MATCH, Style::new().fg(c.or).bold()),
            (ui::BORDER, Style::new().fg(c.tx)),
            (ui::SCROLLBAR, Style::new().fg(c.tx_3)),
            (ui::SIGNATURE_ACTIVE, Style::new().bold().underlined()),
            (ui::LINENR, Style::new().fg(c.tx_3)),
            (ui::LINENR_SELECTED, Style::new().fg(c.tx)),
            (ui::SELECTION, Style::new().bg(c.ui_2)),
            (ui::SELECTION_PRIMARY, Style::new().bg(c.ui_2)),
            (ui::CURSORLINE, Style::new().bg(c.bg_2)),
            (ui::CURSOR_MATCH, Style::new().bold()),
            (ui::CURSOR_SECONDARY, Style::new().fg(c.tx).bg(c.tx_3)),
            (ui::VIRTUAL_WHITESPACE, Style::new().fg(c.bg_2)),
            (ui::VIRTUAL_INLAY_HINT, Style::new().fg(c.tx_3).bg(c.bg)),
            (ui::VIRTUAL_JUMP_LABEL, Style::new().fg(c.or).bold().underlined()),
            (ui::STATUSLINE, Style::new().fg(c.tx).bg(c.bg_2)),
            (ui::STATUSLINE_INACTIVE, Style::new().fg(c.tx_3).bg(c.bg_2)),
            (ui::STATUSLINE_MODE, Style::new().fg(c.bg).bg(c.bl).bold()),
            (ui::ERROR, Style::new().fg(c.re)),
            (ui::WARNING, Style::new().fg(c.or)),
            (ui::DIAGNOSTIC_WARNING, Style::new().underline_color(c.ye).underlined()),
            (ui::INFO, Style::new().fg(c.ye)),
            (ui::DIAGNOSTIC_INFO, Style::new().underline_color(c.bl).underlined()),
            (ui::HINT, Style::new().fg(c.bl)),
            (ui::DIFF_PLUS, Style::new().fg(c.gr)),
            (ui::DIFF_PLUS_LINE, Style::new().bg(mix(c.gr, c.bg, 18))),
            (ui::DIFF_MINUS, Style::new().fg(c.re)),
            (ui::DIFF_MINUS_LINE, Style::new().bg(mix(c.re, c.bg, 18))),
            (ui::DIFF_DELTA, Style::new().fg(c.ye)),
            (ui::DIFF_DELTA_LINE, Style::new().bg(mix(c.ye, c.bg, 7))),
            (ui::SPLASH_HEADER, Style::new().fg(c.logo)),
            (ui::SPLASH_SHADOW, Style::new().fg(c.logo_shadow)),
            (ui::SPLASH_HIGHLIGHT, Style::new().fg(c.logo_light)),
            (ui::SPLASH_BACKDROP, Style::new().bg(c.logo_backdrop)),
            (ui::SPLASH_POSITIVE, Style::new().fg(c.or).bold()),
        ])
        .with_modes([
            ("insert", Style::new().fg(c.bg).bg(c.or).bold()),
            ("select", Style::new().fg(c.bg).bg(c.ma).bold()),
        ])
        .with_syntax([
            ("attribute", Style::new().fg(c.ye)),
            ("type", Style::new().fg(c.ye)),
            ("constructor", Style::new().fg(c.gr)),
            ("constant", Style::new().fg(c.pu)),
            ("constant.builtin", Style::new().fg(c.ye)),
            ("string", Style::new().fg(c.cy)),
            ("string.regexp", Style::new().fg(c.or)),
            ("string.special", Style::new().fg(c.ye)),
            ("comment", Style::new().fg(c.tx_3)),
            ("variable", Style::new().fg(c.tx)),
            ("variable.builtin", Style::new().fg(c.ma)),
            ("variable.other", Style::new().fg(c.bl)),
            ("punctuation", Style::new().fg(c.tx_2)),
            ("keyword", Style::new().fg(c.gr)),
            ("keyword.control", Style::new().fg(c.re)),
            ("keyword.control.conditional", Style::new().fg(c.gr)),
            ("keyword.control.import", Style::new().fg(c.ye)),
            ("keyword.control.return", Style::new().fg(c.gr)),
            ("keyword.storage.type", Style::new().fg(c.bl)),
            ("keyword.storage.modifier", Style::new().fg(c.bl)),
            ("operator", Style::new().fg(c.tx_2)),
            ("function", Style::new().fg(c.or)),
            ("tag", Style::new().fg(c.bl)),
            ("namespace", Style::new().fg(c.re)),
            ("markup.heading", Style::new().fg(c.or)),
            ("markup.list", Style::new().fg(c.ye)),
            ("markup.bold", Style::new().fg(c.or).bold()),
            ("markup.italic", Style::new().fg(c.or).italic()),
            ("markup.strikethrough", Style::new().crossed_out()),
            ("markup.raw.block", Style::new().fg(c.or)),
            ("markup.link.url", Style::new().fg(c.bl)),
            ("markup.link.text", Style::new().fg(c.ye)),
            ("markup.link.label", Style::new().fg(c.gr)),
            ("markup.quote", Style::new().fg(c.ye)),
            ("markup.raw", Style::new().fg(c.bl)),
            ("ui.text.directory", Style::new().fg(c.or)),
        ])
}
