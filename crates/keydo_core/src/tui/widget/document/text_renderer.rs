use std::cmp::min;

use keydo_stdx::buffer::BufferExt;
use keydo_stdx::rect::RectExt;
use ratatui::buffer::Buffer as RBuffer;
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::Span;
use ropey::str_utils::char_to_byte_idx;

use crate::config::EditorConfig;
use crate::config::WhitespaceConfig;
use crate::graphemes::Grapheme;
use crate::indent::Indentation;
use crate::position::Position;
use crate::theme::Theme;
use crate::tui::widget::document::visible::Viewport;
use crate::whitespace::WhitespaceRenderValue;

#[derive(Debug)]
pub struct TextRenderer<'a> {
    surface: &'a mut RBuffer,
    pub text_style: Style,
    pub whitespace_style: Style,
    pub indent_guide_char: String,
    pub indent_guide_style: Style,
    pub newline: String,
    pub nbsp: String,
    pub nnbsp: String,
    pub space: String,
    pub tab: String,
    pub virtual_tab: String,
    /// Columns a tab advances to the next multiple of.
    pub tab_width: u16,
    /// Columns between indent guides.
    pub indent_width: u16,
    pub starting_indent: usize,
    pub draw_indent_guides: bool,
    pub viewport: Rect,
    pub offset: Position,
}

#[derive(Clone, Copy)]
pub struct GraphemeStyle {
    pub syntax_style: Style,
    pub overlay_style: Style,
}

impl<'a> TextRenderer<'a> {
    pub fn new(
        surface: &'a mut RBuffer,
        theme: &Theme,
        config: &EditorConfig,
        indentation: Indentation,
        offset: Position,
        viewport: Rect,
    ) -> TextRenderer<'a> {
        let WhitespaceConfig { render: ws_render, characters: ws_chars } = &config.whitespace;
        let tab_width = indentation.tab_width();
        let indent_width = indentation.level_width();

        let tab = if ws_render.tab() == WhitespaceRenderValue::All {
            std::iter::once(ws_chars.tab)
                .chain(std::iter::repeat_n(ws_chars.tabpad, tab_width - 1))
                .collect()
        } else {
            " ".repeat(tab_width)
        };
        let virtual_tab = " ".repeat(tab_width);
        let newline = if ws_render.newline() == WhitespaceRenderValue::All {
            ws_chars.newline.into()
        } else {
            " ".to_owned()
        };

        let space = if ws_render.space() == WhitespaceRenderValue::All {
            ws_chars.space.into()
        } else {
            " ".to_owned()
        };
        let nbsp = if ws_render.nbsp() == WhitespaceRenderValue::All {
            ws_chars.nbsp.into()
        } else {
            " ".to_owned()
        };
        let nnbsp = if ws_render.nnbsp() == WhitespaceRenderValue::All {
            ws_chars.nnbsp.into()
        } else {
            " ".to_owned()
        };

        let text_style = theme.get("ui.text");

        TextRenderer {
            surface,
            indent_guide_char: config.indent_guides.character.into(),
            newline,
            nbsp,
            nnbsp,
            space,
            tab,
            virtual_tab,
            whitespace_style: theme.get("ui.virtual.whitespace"),
            tab_width: tab_width as u16,
            indent_width: indent_width as u16,
            starting_indent: offset.col / indent_width
                + !offset.col.is_multiple_of(indent_width) as usize
                + config.indent_guides.skip_levels as usize,
            indent_guide_style: text_style.patch(
                theme
                    .try_get("ui.virtual.indent-guide")
                    .unwrap_or_else(|| theme.get("ui.virtual.whitespace")),
            ),
            text_style,
            draw_indent_guides: config.indent_guides.render,
            viewport,
            offset,
        }
    }

    /// Draws a single `grapheme` at `position` in the text, if all of it is in view.
    pub fn draw_decoration_grapheme(
        &mut self,
        grapheme: Grapheme,
        mut style: Style,
        position: Position,
    ) -> bool {
        let Some(cell) = self.cell_at(position) else {
            return false;
        };
        if !self.column_in_bounds(position.col, grapheme.width()) {
            return false;
        }
        // TODO is it correct to apply the whitspace style to all unicode white spaces?
        if grapheme.is_whitespace() {
            style = style.patch(self.whitespace_style);
        }

        let grapheme = match grapheme {
            Grapheme::Tab { width } => {
                let grapheme_tab_width = char_to_byte_idx(&self.virtual_tab, width);
                &self.virtual_tab[..grapheme_tab_width]
            }
            Grapheme::Other { ref g } if g == "\u{00A0}" => " ",
            Grapheme::Other { ref g } => g,
            Grapheme::Newline => " ",
        };

        self.surface.set_string(cell.x, cell.y, grapheme, style);
        true
    }

    /// Paints `style` across the full width of a visual `row` (block-relative). `set_style`
    /// patches each cell, so glyphs drawn after keep their own fg over this background.
    pub fn fill_line_background(&mut self, row: usize, style: Style) {
        let Some(cell) = self.cell_at(Position::new(row, self.offset.col)) else {
            return;
        };
        let area = Rect::new(self.viewport.x, cell.y, self.viewport.width, 1);
        self.surface.set_style(area, style);
    }

    /// The part of the laid-out text this draws.
    pub(super) fn view(&self) -> Viewport {
        Viewport { area: self.viewport, offset: self.offset }
    }

    /// The cell a grapheme at `position` is drawn in, if it is drawn at all.
    pub fn cell_at(&self, position: Position) -> Option<ratatui::layout::Position> {
        self.view().cell_at(position)
    }

    /// Draws a single `grapheme` at the current render position with a specified `style`.
    pub fn draw_grapheme(
        &mut self,
        grapheme: Grapheme,
        grapheme_style: GraphemeStyle,
        is_virtual: bool,
        last_indent_level: &mut usize,
        is_in_indent_area: &mut bool,
        mut position: Position,
    ) -> usize {
        if position.row < self.offset.row {
            return 0;
        }
        position.row -= self.offset.row;
        let cut_off_start = self.offset.col.saturating_sub(position.col);
        let is_whitespace = grapheme.is_whitespace();

        // TODO is it correct to apply the whitespace style to all unicode white spaces?
        let mut style = grapheme_style.syntax_style;
        if is_whitespace {
            style = style.patch(self.whitespace_style);
        }
        style = style.patch(grapheme_style.overlay_style);

        let width = grapheme.width();
        let space = if is_virtual { " " } else { &self.space };
        let nbsp = if is_virtual { " " } else { &self.nbsp };
        let nnbsp = if is_virtual { " " } else { &self.nnbsp };
        let tab = if is_virtual { &self.virtual_tab } else { &self.tab };
        let grapheme = match grapheme {
            Grapheme::Tab { width } => {
                let grapheme_tab_width = char_to_byte_idx(tab, width);
                &tab[..grapheme_tab_width]
            }
            // TODO special rendering for other whitespaces?
            Grapheme::Other { ref g } if g == " " => space,
            Grapheme::Other { ref g } if g == "\u{00A0}" => nbsp,
            Grapheme::Other { ref g } if g == "\u{202F}" => nnbsp,
            Grapheme::Other { ref g } => g,
            Grapheme::Newline => &self.newline,
        };

        let in_bounds = self.column_in_bounds(position.col, width);

        if in_bounds {
            self.surface.set_string(
                self.viewport.x + (position.col - self.offset.col) as u16,
                self.viewport.y + position.row as u16,
                grapheme,
                style,
            );
        } else if cut_off_start != 0 && cut_off_start < width {
            // partially on screen
            let rect = Rect::new(
                self.viewport.x,
                self.viewport.y + position.row as u16,
                (width - cut_off_start) as u16,
                1,
            );
            self.surface.set_style(rect, style);
        }
        if *is_in_indent_area && !is_whitespace {
            *last_indent_level = position.col;
            *is_in_indent_area = false;
        }

        width
    }

    /// Draws `overlay` at `position` in place of a grapheme `room` columns wide, blanking the
    /// columns it leaves over.
    pub fn draw_overlay_grapheme(
        &mut self,
        overlay: &str,
        room: usize,
        style: GraphemeStyle,
        last_indent_level: &mut usize,
        is_in_indent_area: &mut bool,
        position: Position,
    ) {
        let overlay = Grapheme::Other { g: overlay.into() };
        let width = overlay.width();
        // Drawn as virtual text is, so a space is not drawn as the mark configured for spaces.
        self.draw_grapheme(overlay, style, true, last_indent_level, is_in_indent_area, position);
        for col in width..room {
            self.draw_grapheme(
                Grapheme::Other { g: " ".into() },
                style,
                true,
                last_indent_level,
                is_in_indent_area,
                Position::new(position.row, position.col + col),
            );
        }
    }

    pub fn column_in_bounds(&self, colum: usize, width: usize) -> bool {
        self.offset.col <= colum && colum + width <= self.offset.col + self.viewport.width as usize
    }

    /// Overlay indentation guides ontop of a rendered line
    /// The indentation level is computed in `draw_lines`.
    /// Therefore this function must always be called afterwards.
    pub fn draw_indent_guides(&mut self, indent_level: usize, row: usize) {
        if !self.draw_indent_guides {
            return;
        }
        let Some(row) = row.checked_sub(self.offset.row).and_then(|row| u16::try_from(row).ok())
        else {
            return;
        };

        // Don't draw indent guides outside of view
        let end_indent = min(
            indent_level,
            // Add indent_width - 1 to round up, since the first visible
            // indent might be a bit after offset.col
            self.offset.col + self.viewport.width as usize + (self.indent_width as usize - 1),
        ) / self.indent_width as usize;

        for i in self.starting_indent..end_indent {
            let x = (self.viewport.x as usize + (i * self.indent_width as usize) - self.offset.col)
                as u16;
            let y = self.viewport.y + row;
            debug_assert!(self.surface.in_bounds(x, y));
            self.surface.set_string(x, y, &self.indent_guide_char, self.indent_guide_style);
        }
    }

    pub fn draw_span_abs(&mut self, x: u16, y: u16, span: &Span<'_>, max_width: u16) -> (u16, u16) {
        self.surface.set_span(x, y, span, max_width)
    }

    pub fn set_string(&mut self, x: u16, y: u16, string: impl AsRef<str>, style: Style) {
        if (y as usize) < self.offset.row {
            return;
        }
        self.surface.set_string(x, y + self.viewport.y, string, style)
    }

    pub fn set_stringn(
        &mut self,
        x: u16,
        y: u16,
        string: impl AsRef<str>,
        width: usize,
        style: Style,
    ) {
        if (y as usize) < self.offset.row {
            return;
        }
        self.surface.set_stringn(x, y + self.viewport.y, string, width, style);
    }

    /// Sets the style of an area **within the text viewport* this accounts
    /// both for the renderers vertical offset and its viewport
    pub fn set_style(&mut self, mut area: Rect, style: Style) {
        area = area.clip_top(self.offset.row as u16);
        area.y += self.viewport.y;
        self.surface.set_style(area, style);
    }

    #[allow(clippy::too_many_arguments)]
    pub fn set_string_truncated(
        &mut self,
        x: u16,
        y: u16,
        string: &str,
        width: usize,
        style: impl Fn(usize) -> Style, // Map a grapheme's string offset to a style
        ellipsis: bool,
        truncate_start: bool,
    ) -> (u16, u16) {
        if (y as usize) < self.offset.row {
            return (x, y);
        }
        self.surface.set_string_truncated(
            x,
            y + self.viewport.y,
            string,
            width,
            style,
            ellipsis,
            truncate_start,
        )
    }
}

#[cfg(test)]
mod tests {
    use std::num::NonZeroU16;

    use ratatui::buffer::Buffer as RBuffer;
    use ratatui::layout::Rect;
    use ratatui::style::Color;
    use ratatui::style::Style;

    use super::*;
    use crate::indent::IndentStyle;

    fn indentation() -> Indentation {
        Indentation::new(IndentStyle::Spaces(4), NonZeroU16::new(4).unwrap())
    }

    #[test]
    fn fill_line_background_survives_text_and_fills_trailing_cells() {
        let cfg = EditorConfig::default();
        let theme = Theme::default();
        let area = Rect::new(0, 0, 5, 2);
        let mut surface = RBuffer::empty(area);
        let mut renderer =
            TextRenderer::new(&mut surface, &theme, &cfg, indentation(), Position::new(0, 0), area);

        renderer.fill_line_background(0, Style::new().bg(Color::Blue));
        // A syntax glyph carries only fg; the background must show through.
        renderer.draw_decoration_grapheme(
            Grapheme::new("x".into(), 0, renderer.tab_width),
            Style::new().fg(Color::Red),
            Position::new(0, 0),
        );

        assert_eq!(surface[(0, 0)].fg, Color::Red, "text fg wins");
        assert_eq!(surface[(0, 0)].bg, Color::Blue, "bg shows under text");
        assert_eq!(surface[(4, 0)].bg, Color::Blue, "trailing empty cell filled");
    }

    #[test]
    fn a_decoration_grapheme_that_would_cross_the_viewport_edge_is_not_drawn() {
        let config = EditorConfig::default();
        let theme = Theme::default();
        let mut surface = RBuffer::empty(Rect::new(0, 0, 10, 1));
        surface.set_string(0, 0, "##########", Style::new());
        let viewport = Rect::new(0, 0, 5, 1);
        let mut renderer = TextRenderer::new(
            &mut surface,
            &theme,
            &config,
            indentation(),
            Position::new(0, 0),
            viewport,
        );

        let drawn = renderer.draw_decoration_grapheme(
            Grapheme::new("中".into(), 4, renderer.tab_width),
            Style::new(),
            Position::new(0, 4),
        );

        assert!(!drawn);
        let row: String = (0..10).map(|x| surface[(x, 0)].symbol()).collect();
        assert_eq!(row, "##########");
    }
}
