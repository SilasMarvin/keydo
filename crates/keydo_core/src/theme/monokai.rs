//! Wimer Hazenberg's Monokai, from VS Code, <https://github.com/microsoft/vscode>, adapted from its
//! Helix port.
//!
//! License: MIT (see `licenses/vscode.LICENSE`).

use ratatui::style::Color;
use ratatui::style::Style;

use crate::theme::MONOKAI;
use crate::theme::Theme;
use crate::theme::mix;
use crate::theme::ui;

struct Palette {
    background: Color,
    variable: Color,
    keyword: Color,
    types: Color,
    blue: Color,
    variable_parameter: Color,
    magenta: Color,
    comment: Color,
    yellow: Color,
    regex: Color,
    widget: Color,
    selection: Color,
    border: Color,
    linenr_selected: Color,
    dim_selection: Color,
    selection_primary_bg: Color,
    line: Color,
    cursor_match: Color,
    cursor: Color,
    active_text: Color,
    statusline_inactive_bg: Color,
    error: Color,
    warning: Color,
    info: Color,
    hint: Color,
    logo_shadow: Color,
    logo_light: Color,
    logo_backdrop: Color,
}

const PALETTE: Palette = Palette {
    background: Color::from_u32(0x272822),
    variable: Color::from_u32(0xf8f8f2),
    keyword: Color::from_u32(0xf92672),
    types: Color::from_u32(0xa6e22e),
    blue: Color::from_u32(0x66d9ef),
    variable_parameter: Color::from_u32(0xfd971f),
    magenta: Color::from_u32(0xae81ff),
    comment: Color::from_u32(0x88846f),
    yellow: Color::from_u32(0xe6db74),
    regex: Color::from_u32(0xce9178),
    widget: Color::from_u32(0x1e1f1c),
    selection: Color::from_u32(0x414339),
    border: Color::from_u32(0x90908a),
    linenr_selected: Color::from_u32(0xc2c2bf),
    dim_selection: Color::from_u32(0x575a5a),
    selection_primary_bg: Color::from_u32(0x575b61),
    line: Color::from_u32(0x3e3d32),
    cursor_match: Color::from_u32(0x888888),
    cursor: Color::from_u32(0xa6a6a6),
    active_text: Color::from_u32(0xffffff),
    statusline_inactive_bg: Color::from_u32(0x75715e),
    error: Color::from_u32(0xf48771),
    warning: Color::from_u32(0xcca700),
    info: Color::from_u32(0x75beff),
    hint: Color::from_u32(0xeeeeb3),
    logo_shadow: Color::from_u32(0xd7d7d1),
    logo_light: Color::from_u32(0xf98fb2),
    logo_backdrop: Color::from_u32(0x1c1c18),
};

pub(super) fn themes() -> [Theme; 1] {
    [theme(MONOKAI, &PALETTE)]
}

fn theme(name: &str, c: &Palette) -> Theme {
    Theme::new(name)
        .with([
            (ui::BACKGROUND, Style::new().bg(c.background)),
            (ui::TEXT, Style::new().fg(c.variable)),
            (ui::TEXT_MUTED, Style::new().fg(c.comment)),
            (ui::HEADING, Style::new().fg(c.variable).bold()),
            (ui::POPUP, Style::new().fg(c.variable).bg(c.widget)),
            (ui::MENU_SELECTED, Style::new().bg(c.selection)),
            (ui::MENU_MATCH, Style::new().fg(c.keyword).bold()),
            (ui::BORDER, Style::new().fg(c.border)),
            (ui::SCROLLBAR, Style::new().fg(c.border)),
            (ui::SIGNATURE_ACTIVE, Style::new().bold().underlined()),
            (ui::LINENR, Style::new().fg(c.border)),
            (ui::LINENR_SELECTED, Style::new().fg(c.linenr_selected)),
            (ui::SELECTION, Style::new().bg(c.dim_selection)),
            (ui::SELECTION_PRIMARY, Style::new().bg(c.selection_primary_bg)),
            (ui::CURSORLINE, Style::new().bg(c.line)),
            (ui::CURSOR_MATCH, Style::new().fg(c.cursor_match).reversed()),
            (ui::CURSOR_SECONDARY, Style::new().fg(c.cursor).reversed()),
            (ui::VIRTUAL_WHITESPACE, Style::new().fg(c.comment)),
            (ui::VIRTUAL_INLAY_HINT, Style::new().fg(c.comment)),
            (ui::VIRTUAL_JUMP_LABEL, Style::new().fg(c.variable_parameter).bold()),
            (ui::STATUSLINE, Style::new().fg(c.active_text).bg(c.selection)),
            (ui::STATUSLINE_INACTIVE, Style::new().fg(c.active_text).bg(c.statusline_inactive_bg)),
            (ui::STATUSLINE_MODE, Style::new().fg(c.background).bg(c.types).bold()),
            (ui::ERROR, Style::new().fg(c.error)),
            (ui::WARNING, Style::new().fg(c.warning)),
            (ui::INFO, Style::new().fg(c.info)),
            (ui::HINT, Style::new().fg(c.hint)),
            (ui::DIFF_PLUS, Style::new().fg(c.types)),
            (ui::DIFF_PLUS_LINE, Style::new().bg(mix(c.types, c.background, 18))),
            (ui::DIFF_MINUS, Style::new().fg(c.keyword)),
            (ui::DIFF_MINUS_LINE, Style::new().bg(mix(c.keyword, c.background, 18))),
            (ui::DIFF_DELTA, Style::new().fg(c.variable_parameter)),
            (ui::DIFF_DELTA_LINE, Style::new().bg(mix(c.variable_parameter, c.background, 7))),
            (ui::SPLASH_HEADER, Style::new().fg(c.variable)),
            (ui::SPLASH_SHADOW, Style::new().fg(c.logo_shadow)),
            (ui::SPLASH_HIGHLIGHT, Style::new().fg(c.logo_light)),
            (ui::SPLASH_BACKDROP, Style::new().bg(c.logo_backdrop)),
            (ui::SPLASH_POSITIVE, Style::new().fg(c.keyword).bold()),
        ])
        .with_modes([
            ("insert", Style::new().fg(c.background).bg(c.yellow).bold()),
            ("select", Style::new().fg(c.background).bg(c.keyword).bold()),
        ])
        .with_syntax([
            ("tag", Style::new().fg(c.keyword)),
            ("namespace", Style::new().fg(c.types)),
            ("type", Style::new().fg(c.types)),
            ("type.builtin", Style::new().fg(c.blue)),
            ("type.enum.variant", Style::new().fg(c.variable)),
            ("constructor", Style::new().fg(c.types)),
            ("keyword", Style::new().fg(c.keyword)),
            ("label", Style::new().fg(c.keyword)),
            ("special", Style::new().fg(c.keyword)),
            ("operator", Style::new().fg(c.variable)),
            ("punctuation", Style::new().fg(c.variable)),
            ("variable", Style::new().fg(c.variable)),
            ("variable.parameter", Style::new().fg(c.variable_parameter)),
            ("variable.builtin", Style::new().fg(c.keyword)),
            ("constant", Style::new().fg(c.variable)),
            ("constant.builtin", Style::new().fg(c.magenta)),
            ("function", Style::new().fg(c.types)),
            ("function.macro", Style::new().fg(c.keyword)),
            ("attribute", Style::new().fg(c.types)),
            ("comment", Style::new().fg(c.comment)),
            ("string", Style::new().fg(c.yellow)),
            ("constant.character", Style::new().fg(c.yellow)),
            ("string.regexp", Style::new().fg(c.regex)),
            ("constant.numeric", Style::new().fg(c.magenta)),
            ("constant.character.escape", Style::new().fg(c.magenta)),
            ("markup.heading", Style::new().fg(c.blue)),
            ("markup.list", Style::new().fg(c.keyword)),
            ("markup.bold", Style::new().fg(c.yellow).bold()),
            ("markup.italic", Style::new().fg(c.magenta).italic()),
            ("markup.strikethrough", Style::new().crossed_out()),
            ("markup.link.url", Style::new().fg(c.yellow).underlined()),
            ("markup.link.text", Style::new().fg(c.keyword)),
            ("markup.quote", Style::new().fg(c.blue)),
            ("markup.raw", Style::new().fg(c.types)),
            ("ui.text.directory", Style::new().fg(c.types)),
        ])
}
