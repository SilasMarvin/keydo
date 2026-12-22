//! Noctis Bordo and Noctis Lux, ported from <https://github.com/liviuschera/noctis>.
//!
//! Author: Liviu Schera. License: MIT (see `licenses/noctis.LICENSE`).
//!
//! Syntax colors follow the upstream palettes in `src/colors.mjs` and the scope groups in
//! `src/syntax.mjs`. Translucent VS Code colors are pre-blended over the editor background.

use ratatui::style::Color;
use ratatui::style::Style;

use crate::theme::Theme;
use crate::theme::ui;

/// The colors a Noctis theme is drawn from.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Noctis {
    pub bg: Color,
    pub bg_dark: Color,
    pub bg_line: Color,
    pub fg: Color,
    pub fg_bright: Color,
    pub comment: Color,
    pub keyword: Color,
    pub variable: Color,
    pub annotation: Color,
    pub constant: Color,
    pub tag: Color,
    pub string: Color,
    pub string_interpolated: Color,
    pub number: Color,
    pub function: Color,
    pub support: Color,
    pub misc: Color,
    pub linenr: Color,
    pub linenr_active: Color,
    pub statusline_fg: Color,
    pub selection: Color,
    pub selection_primary: Color,
    pub whitespace: Color,
    pub indent_guide: Color,
    pub error: Color,
    pub warning: Color,
    pub info: Color,
    pub hint: Color,
    pub git_add: Color,
    pub git_change: Color,
    pub git_delete: Color,
    pub diff_add_bg: Color,
    pub diff_change_bg: Color,
    pub diff_delete_bg: Color,
    /// The splash screen's logo.
    pub logo: Color,
    pub logo_shadow: Color,
    /// The light that crosses the logo.
    pub logo_light: Color,
}

impl Noctis {
    /// The dark palette of [`NOCTIS_BORDO`](crate::theme::NOCTIS_BORDO).
    pub fn bordo() -> Self {
        Self {
            bg: Color::from_u32(0x322a2d),
            bg_dark: Color::from_u32(0x2c2528),
            bg_line: Color::from_u32(0x3f2f34),
            fg: Color::from_u32(0xcbbec2),
            fg_bright: Color::from_u32(0xddd5d7),
            comment: Color::from_u32(0x8b747c),
            keyword: Color::from_u32(0xdf769b),
            variable: Color::from_u32(0xe4b781),
            annotation: Color::from_u32(0xd67e5c),
            constant: Color::from_u32(0xd5971a),
            tag: Color::from_u32(0xe66533),
            string: Color::from_u32(0x49e9a6),
            string_interpolated: Color::from_u32(0x16b673),
            number: Color::from_u32(0x7060eb),
            function: Color::from_u32(0x16a3b6),
            support: Color::from_u32(0x49d6e9),
            misc: Color::from_u32(0x49ace9),
            linenr: Color::from_u32(0x715b63),
            linenr_active: Color::from_u32(0xbb778f),
            statusline_fg: Color::from_u32(0x997582),
            selection: Color::from_u32(0x544349),
            selection_primary: Color::from_u32(0x713d4f),
            whitespace: Color::from_u32(0x4d3f44),
            indent_guide: Color::from_u32(0x48373d),
            error: Color::from_u32(0xe34e1c),
            warning: Color::from_u32(0xe69533),
            info: Color::from_u32(0x40d4e7),
            hint: Color::from_u32(0x49e9a6),
            git_add: Color::from_u32(0x8ce99a),
            git_change: Color::from_u32(0xffc180),
            git_delete: Color::from_u32(0xe34e1c),
            diff_add_bg: Color::from_u32(0x35473f),
            diff_change_bg: Color::from_u32(0x4d3f3a),
            diff_delete_bg: Color::from_u32(0x4d2f2a),
            logo: Color::from_u32(0xdf769b),
            logo_shadow: Color::from_u32(0x713d4f),
            logo_light: Color::from_u32(0xddd5d7),
        }
    }

    /// The light palette of [`NOCTIS_LUX`](crate::theme::NOCTIS_LUX).
    pub fn lux() -> Self {
        Self {
            bg: Color::from_u32(0xfef8ec),
            bg_dark: Color::from_u32(0xf0e9d6),
            bg_line: Color::from_u32(0xdaeeee),
            fg: Color::from_u32(0x005661),
            fg_bright: Color::from_u32(0x004d57),
            comment: Color::from_u32(0x8ca6a6),
            keyword: Color::from_u32(0xff5792),
            variable: Color::from_u32(0xfa8900),
            annotation: Color::from_u32(0xb3694d),
            constant: Color::from_u32(0xa88c00),
            tag: Color::from_u32(0xe64100),
            string: Color::from_u32(0x00b368),
            string_interpolated: Color::from_u32(0x009456),
            number: Color::from_u32(0x5842ff),
            function: Color::from_u32(0x0095a8),
            support: Color::from_u32(0x00bdd6),
            misc: Color::from_u32(0x0094f0),
            linenr: Color::from_u32(0xa0abac),
            linenr_active: Color::from_u32(0x0099ad),
            statusline_fg: Color::from_u32(0x0099ad),
            selection: Color::from_u32(0xd8eeec),
            selection_primary: Color::from_u32(0xb1dad8),
            whitespace: Color::from_u32(0xded3cf),
            indent_guide: Color::from_u32(0xe1d7d2),
            error: Color::from_u32(0xff4000),
            warning: Color::from_u32(0xe69533),
            info: Color::from_u32(0x0099ad),
            hint: Color::from_u32(0x58cc6d),
            git_add: Color::from_u32(0x009456),
            git_change: Color::from_u32(0xe9a149),
            git_delete: Color::from_u32(0xff4000),
            diff_add_bg: Color::from_u32(0xd8eed8),
            diff_change_bg: Color::from_u32(0xfbebd4),
            diff_delete_bg: Color::from_u32(0xfedcc9),
            // The logo is drawn in dots, which only a dark color keeps readable on a light
            // background.
            logo: Color::from_u32(0x005661),
            logo_shadow: Color::from_u32(0x004d57),
            logo_light: Color::from_u32(0x0095a8),
        }
    }

    /// These colors as a theme called `name`.
    pub fn theme(&self, name: impl Into<String>) -> Theme {
        Theme::new(name)
            .with([
                (ui::BACKGROUND, Style::new().bg(self.bg)),
                (ui::TEXT, Style::new().fg(self.fg)),
                (ui::TEXT_MUTED, Style::new().fg(self.comment)),
                (ui::LINENR, Style::new().fg(self.linenr)),
                (ui::LINENR_SELECTED, Style::new().fg(self.linenr_active)),
                (ui::SELECTION, Style::new().bg(self.selection)),
                (ui::SELECTION_PRIMARY, Style::new().bg(self.selection_primary)),
                (ui::CURSOR_SECONDARY, Style::new().fg(self.bg).bg(self.linenr_active)),
                (ui::VIRTUAL_WHITESPACE, Style::new().fg(self.whitespace)),
                (ui::VIRTUAL_INDENT_GUIDE, Style::new().fg(self.indent_guide)),
                (ui::VIRTUAL_INLAY_HINT, Style::new().fg(self.comment).italic()),
                (ui::MENU_SELECTED, Style::new().bg(self.selection_primary)),
                (ui::SCROLLBAR, Style::new().fg(self.comment)),
                (ui::MENU_MATCH, Style::new().fg(self.misc).bold()),
                (ui::BORDER, Style::new().fg(self.linenr)),
                (ui::HEADING, Style::new().fg(self.fg_bright).bold()),
                (
                    ui::SIGNATURE_ACTIVE,
                    Style::new().underline_color(self.fg_bright).bold().underlined(),
                ),
                (ui::SPLASH_SHADOW, Style::new().fg(self.logo_shadow)),
                (ui::SPLASH_HEADER, Style::new().fg(self.logo)),
                (ui::SPLASH_HIGHLIGHT, Style::new().fg(self.logo_light)),
                (ui::SPLASH_POSITIVE, Style::new().fg(self.string).bold()),
                (ui::STATUSLINE, Style::new().fg(self.statusline_fg).bg(self.bg_dark)),
                (ui::STATUSLINE_MODE, Style::new().fg(self.bg).bg(self.keyword).bold()),
                (ui::ERROR, Style::new().fg(self.error)),
                (ui::WARNING, Style::new().fg(self.warning)),
                (ui::INFO, Style::new().fg(self.info)),
                (ui::HINT, Style::new().fg(self.hint)),
                (ui::DIAGNOSTIC_ERROR, Style::new().underline_color(self.error).underlined()),
                (ui::DIAGNOSTIC_WARNING, Style::new().underline_color(self.warning).underlined()),
                (ui::DIAGNOSTIC_INFO, Style::new().underline_color(self.info).underlined()),
                (ui::DIAGNOSTIC_HINT, Style::new().underline_color(self.hint).underlined()),
                (ui::DIFF_PLUS, Style::new().fg(self.git_add)),
                (ui::DIFF_DELTA, Style::new().fg(self.git_change)),
                (ui::DIFF_MINUS, Style::new().fg(self.git_delete)),
                (ui::DIFF_PLUS_LINE, Style::new().bg(self.diff_add_bg)),
                (ui::DIFF_DELTA_LINE, Style::new().bg(self.diff_change_bg)),
                (ui::DIFF_MINUS_LINE, Style::new().bg(self.diff_delete_bg)),
            ])
            .with_modes([
                ("insert", Style::new().fg(self.bg).bg(self.string).bold()),
                ("select", Style::new().fg(self.bg).bg(self.misc).bold()),
            ])
            .with_syntax([
                ("attribute", Style::new().fg(self.annotation)),
                ("comment", Style::new().fg(self.comment).italic()),
                ("constant", Style::new().fg(self.constant)),
                ("constant.builtin", Style::new().fg(self.number)),
                ("constant.character", Style::new().fg(self.string)),
                ("constant.character.escape", Style::new().fg(self.fg)),
                ("constant.numeric", Style::new().fg(self.number)),
                ("number", Style::new().fg(self.number)),
                ("constructor", Style::new().fg(self.support)),
                ("function", Style::new().fg(self.function)),
                ("function.builtin", Style::new().fg(self.support)),
                ("keyword", Style::new().fg(self.keyword).bold()),
                ("keyword.storage.modifier", Style::new().fg(self.keyword).italic()),
                ("label", Style::new().fg(self.tag).italic()),
                ("module", Style::new().fg(self.variable)),
                ("namespace", Style::new().fg(self.variable)),
                ("operator", Style::new().fg(self.keyword).bold()),
                ("property", Style::new().fg(self.function)),
                ("punctuation", Style::new().fg(self.fg)),
                ("special", Style::new().fg(self.misc)),
                ("string", Style::new().fg(self.string)),
                ("string.escape", Style::new().fg(self.fg)),
                ("string.regexp", Style::new().fg(self.string_interpolated)),
                ("tag", Style::new().fg(self.tag)),
                ("type", Style::new().fg(self.support)),
                ("type.builtin", Style::new().fg(self.annotation)),
                ("type.parameter", Style::new().fg(self.annotation)),
                ("variable", Style::new().fg(self.variable)),
                ("variable.builtin", Style::new().fg(self.tag).italic()),
                ("markup.heading", Style::new().fg(self.support).bold()),
                ("markup.heading.marker", Style::new().fg(self.comment)),
                ("markup.bold", Style::new().bold()),
                ("markup.italic", Style::new().italic()),
                ("markup.strikethrough", Style::new().crossed_out()),
                ("markup.quote", Style::new().fg(self.constant).italic()),
                ("markup.list", Style::new().fg(self.fg)),
                ("markup.list.checked", Style::new().fg(self.string).bold()),
                ("markup.list.unchecked", Style::new().fg(self.constant).bold()),
                ("markup.raw", Style::new().fg(self.string_interpolated)),
                ("markup.link.text", Style::new().fg(self.function)),
                ("markup.link.label", Style::new().fg(self.misc)),
                ("markup.link.url", Style::new().fg(self.function).underlined()),
            ])
    }
}
