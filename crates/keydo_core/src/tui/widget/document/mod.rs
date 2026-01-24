use std::sync::Arc;

use encoding_rs as encoding;
use keydo_stdx::rope::RopeSliceExt;
use parking_lot::RwLock;
use ratatui::buffer::Buffer as TuiBuffer;
use ratatui::layout::Rect;
use ratatui::style::Style;
use ropey::Rope;
use ropey::RopeSlice;
use tree_house::highlighter::HighlightEvent;
use url::Url;

use crate::config::GlobalConfig;
use crate::dispatch::DispatchBus;
use crate::line_ending::NATIVE_LINE_ENDING;
use crate::line_ending::auto_detect_line_ending;
use crate::position::char_idx_at_visual_offset;
use crate::position::visual_offset_from_anchor;
use crate::position::visual_offset_from_block;
use crate::selection::Selection;
use crate::syntax::Highlighter;
use crate::syntax::Loader;
use crate::theme::Theme;
use crate::tui::widget::RenderContext;
use crate::tui::widget::Renderable;
use crate::tui::widget::document::formatter::DocumentFormatter;
use crate::tui::widget::document::formatter::GraphemeSource;
use crate::tui::widget::document::formatter::TextFormat;
use crate::tui::widget::document::text_annotation::TextAnnotations;
use crate::tui::widget::document::text_decorations::DecorationManager;
use crate::tui::widget::document::text_renderer::GraphemeStyle;
use crate::tui::widget::document::text_renderer::TextRenderer;

pub mod formatter;
pub mod save;
pub mod text_annotation;
pub mod text_decorations;
pub mod text_renderer;

#[derive(Debug, PartialEq, Eq, Copy, Clone)]
pub struct LinePos {
    /// Indicates whether the given visual line
    /// is the first visual line of the given document line
    pub first_visual_line: bool,
    /// The line index of the document line that contains the given visual line
    pub doc_line: usize,
    /// Vertical offset from the top of the inner view area
    pub visual_line: u16,
}

pub struct Document {
    pub buffer: Arc<RwLock<crate::buffer::Buffer>>,
    pub state: DocumentState,
    pub selection: Selection,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ViewPosition {
    pub anchor: usize,
    pub horizontal_offset: usize,
    pub vertical_offset: usize,
}

#[derive(Debug, Clone, Copy)]
pub struct DocumentState {
    pub view_position: ViewPosition,
    pub last_area: Option<Rect>,
    pub tab_size: u16,
    pub scrolloff: u16,
}

impl Document {
    pub fn new(buffer: Arc<RwLock<crate::buffer::Buffer>>) -> Self {
        Self {
            buffer,
            state: DocumentState {
                view_position: ViewPosition::default(),
                last_area: None,
                tab_size: 4,
                scrolloff: 3,
            },
            selection: Selection::point(0),
        }
    }

    // TODO: Finalize this -- maybe axe it entirely? I'm not sure
    pub fn from_rope(url: Url, rope: Rope) -> Self {
        let line_ending = auto_detect_line_ending(&rope).unwrap_or(NATIVE_LINE_ENDING);
        let buffer = crate::buffer::Buffer {
            id: rand::random(),
            url,
            rope,
            line_ending,
            exists: false,
            last_saved_time: None,
            encoding: encoding::UTF_8,
            has_bom: false,
            language: None,
        };
        Self::new(Arc::new(RwLock::new(buffer)))
    }

    pub fn save_buffer(&self, dispatch: DispatchBus) {
        save::save_buffer(Arc::clone(&self.buffer), dispatch);
    }

    pub fn cursor_position(
        &self,
        area: Rect,
        config: &GlobalConfig,
    ) -> Option<ratatui::layout::Position> {
        if area.width == 0 || area.height == 0 {
            return None;
        }

        let buffer_guard = self.buffer.read();
        let rope = &buffer_guard.rope;
        let doc = rope.slice(..);

        let text_fmt = TextFormat::from_config(&config.editor, None, area.width, None);
        let annotations = TextAnnotations::default();
        let view_pos = self.state.view_position;
        let cursor = self.cursor_char(doc);

        let mut visual_pos = visual_offset_from_anchor(
            doc,
            view_pos.anchor,
            cursor,
            &text_fmt,
            &annotations,
            area.height as usize,
        )
        .ok()?
        .0;

        if visual_pos.row < view_pos.vertical_offset {
            return None;
        }
        if visual_pos.row >= view_pos.vertical_offset + area.height as usize {
            return None;
        }
        visual_pos.row -= view_pos.vertical_offset;
        visual_pos.col = visual_pos.col.saturating_sub(view_pos.horizontal_offset);
        if visual_pos.col >= area.width as usize {
            return None;
        }

        Some(ratatui::layout::Position {
            x: area.x + visual_pos.col as u16,
            y: area.y + visual_pos.row as u16,
        })
    }

    pub fn render_with_config(
        &mut self,
        area: Rect,
        buf: &mut TuiBuffer,
        config: &GlobalConfig,
        theme: &Theme,
        loader: &Loader,
    ) {
        let buffer_guard = self.buffer.read();
        let rope = &buffer_guard.rope;

        let scrolloff = config.editor.scrolloff as usize;

        let doc = rope.slice(..);
        let text_fmt = TextFormat::from_config(&config.editor, None, area.width, None);
        let annotations = TextAnnotations::default();

        self.state.last_area = Some(area);
        self.state.tab_size = config.editor.indent_width.max(1);
        self.state.scrolloff = config.editor.scrolloff;

        let cursor = self.cursor_char(doc);
        let view_pos = self.state.view_position;

        self.state.view_position =
            updated_view_position(view_pos, cursor, doc, area, &text_fmt, &annotations, scrolloff);

        let syntax_highlighter =
            buffer_guard.language.as_ref().and_then(|state| state.syntax.as_ref()).map(|syntax| {
                let row = doc.char_to_line(view_pos.anchor.min(doc.len_chars()));
                let range = viewport_byte_range(doc, row, area.height);
                let range = range.start as u32..range.end as u32;
                syntax.highlighter(doc, loader, range)
            });

        let text_renderer = TextRenderer::new(
            buf,
            theme,
            &config.editor,
            crate::position::Position::new(view_pos.vertical_offset, view_pos.horizontal_offset),
            area,
        );
        self.render_text(
            area,
            text_renderer,
            doc,
            &text_fmt,
            &annotations,
            theme,
            syntax_highlighter,
        );
    }

    fn cursor_char(&self, doc: RopeSlice<'_>) -> usize {
        self.selection.primary().cursor(doc)
    }

    fn render_text(
        &self,
        area: Rect,
        mut text_renderer: TextRenderer,
        doc: RopeSlice<'_>,
        text_fmt: &TextFormat,
        annotations: &TextAnnotations,
        theme: &Theme,
        syntax_highlighter: Option<Highlighter<'_>>,
    ) {
        let view_pos = self.state.view_position;
        let row_off =
            visual_offset_from_block(doc, view_pos.anchor, view_pos.anchor, text_fmt, annotations)
                .0
                .row;

        // TODO: Move this decorations manager. There should be some apply decorations or add
        // decorations option to widgets maybe? Or plugins? I'm not really sure but basically we
        // want some way to let plugins add decorations
        let mut decorations = DecorationManager::default();
        let mut formatter =
            DocumentFormatter::new_at_prev_checkpoint(doc, text_fmt, annotations, view_pos.anchor);
        let mut syntax_highlighter =
            SyntaxHighlighter::new(syntax_highlighter, doc, theme, text_renderer.text_style);

        let mut last_line_pos =
            LinePos { first_visual_line: false, doc_line: usize::MAX, visual_line: u16::MAX };
        let _max_row = view_pos.vertical_offset + area.height as usize;
        let mut last_line_end = 0;
        let mut is_in_indent_area = true;
        let mut last_line_indent_level = 0;
        let mut reached_view_top = false;

        while let Some(mut grapheme) = formatter.next() {
            // skip any graphemes on visual lines before the block start
            if grapheme.visual_pos.row < row_off {
                continue;
            }
            grapheme.visual_pos.row -= row_off;
            if !reached_view_top {
                decorations.prepare_for_rendering(grapheme.char_idx);
                reached_view_top = true;
            }

            // if the end of the viewport is reached stop rendering
            if grapheme.visual_pos.row as u16
                >= text_renderer.viewport.height + text_renderer.offset.row as u16
            {
                break;
            }

            // apply decorations before rendering a new line
            if grapheme.visual_pos.row as u16 != last_line_pos.visual_line {
                // we initiate doc_line with usize::MAX because no file
                // can reach that size (memory allocations are limited to isize::MAX)
                // initially there is no "previous" line (so doc_line is set to usize::MAX)
                // in that case we don't need to draw indent guides/virtual text
                if last_line_pos.doc_line != usize::MAX {
                    // draw indent guides for the last line
                    text_renderer
                        .draw_indent_guides(last_line_indent_level, last_line_pos.visual_line);
                    is_in_indent_area = true;
                    decorations.render_virtual_lines(
                        &mut text_renderer,
                        last_line_pos,
                        last_line_end,
                    )
                }
                last_line_pos = LinePos {
                    first_visual_line: grapheme.line_idx != last_line_pos.doc_line,
                    doc_line: grapheme.line_idx,
                    visual_line: grapheme.visual_pos.row as u16,
                };
                decorations.decorate_line(&mut text_renderer, last_line_pos);
            }

            while grapheme.char_idx >= syntax_highlighter.pos {
                syntax_highlighter.advance();
            }

            let grapheme_style = if let GraphemeSource::VirtualText { highlight } = grapheme.source
            {
                let mut style = text_renderer.text_style;
                if let Some(highlight) = highlight {
                    style = style.patch(theme.highlight(highlight));
                }
                GraphemeStyle { syntax_style: style, overlay_style: Style::default() }
            } else {
                GraphemeStyle {
                    syntax_style: syntax_highlighter.style,
                    overlay_style: Style::default(),
                }
            };

            decorations.decorate_grapheme(&mut text_renderer, &grapheme);

            let is_virtual = grapheme.is_virtual();
            let grapheme_width = text_renderer.draw_grapheme(
                grapheme.raw,
                grapheme_style,
                is_virtual,
                &mut last_line_indent_level,
                &mut is_in_indent_area,
                grapheme.visual_pos,
            );
            last_line_end = grapheme.visual_pos.col + grapheme_width;
        }

        text_renderer.draw_indent_guides(last_line_indent_level, last_line_pos.visual_line);
        decorations.render_virtual_lines(&mut text_renderer, last_line_pos, last_line_end);
    }
}

fn viewport_byte_range(text: RopeSlice<'_>, row: usize, height: u16) -> std::ops::Range<usize> {
    let last_line = text.len_lines().saturating_sub(1);
    let last_visible_line = (row + height as usize).saturating_sub(1).min(last_line);
    let start = text.line_to_byte(row.min(last_line));
    let end = text.line_to_byte(last_visible_line + 1);
    start..end
}

struct SyntaxHighlighter<'h, 'r, 't> {
    inner: Option<Highlighter<'h>>,
    text: RopeSlice<'r>,
    /// The character index of the next highlight event, or `usize::MAX` if the highlighter is
    /// finished.
    pos: usize,
    theme: &'t Theme,
    text_style: Style,
    style: Style,
}

impl<'h, 'r, 't> SyntaxHighlighter<'h, 'r, 't> {
    fn new(
        inner: Option<Highlighter<'h>>,
        text: RopeSlice<'r>,
        theme: &'t Theme,
        text_style: Style,
    ) -> Self {
        let mut highlighter = Self { inner, text, pos: 0, theme, style: text_style, text_style };
        highlighter.update_pos();
        highlighter
    }

    fn update_pos(&mut self) {
        self.pos = self
            .inner
            .as_ref()
            .and_then(|highlighter| {
                let next_byte_idx = highlighter.next_event_offset();
                (next_byte_idx != u32::MAX).then(|| {
                    self.text.byte_to_char(self.text.ceil_char_boundary(next_byte_idx as usize))
                })
            })
            .unwrap_or(usize::MAX);
    }

    fn advance(&mut self) {
        let Some(highlighter) = self.inner.as_mut() else {
            return;
        };

        let (event, highlights) = highlighter.advance();
        let base = match event {
            HighlightEvent::Refresh => self.text_style,
            HighlightEvent::Push => self.style,
        };

        self.style =
            highlights.fold(base, |acc, highlight| acc.patch(self.theme.highlight(highlight)));
        self.update_pos();
    }
}

fn updated_view_position(
    mut view_pos: ViewPosition,
    cursor: usize,
    doc: RopeSlice<'_>,
    area: Rect,
    text_fmt: &TextFormat,
    annotations: &TextAnnotations,
    scrolloff: usize,
) -> ViewPosition {
    view_pos.anchor = view_pos.anchor.min(doc.len_chars());
    let vertical_viewport_end = view_pos.vertical_offset + area.height as usize;
    let (scrolloff_top, scrolloff_bottom) = (
        scrolloff.min(area.height.saturating_sub(1) as usize / 2),
        scrolloff.min(area.height as usize / 2),
    );
    let (scrolloff_left, scrolloff_right) = (
        scrolloff.min(area.width.saturating_sub(1) as usize / 2),
        scrolloff.min(area.width as usize / 2),
    );

    let off = visual_offset_from_anchor(
        doc,
        view_pos.anchor,
        cursor,
        text_fmt,
        annotations,
        vertical_viewport_end,
    );

    let (new_anchor, at_top) = match off {
        Ok((visual_pos, _)) if visual_pos.row < scrolloff_top + view_pos.vertical_offset => {
            (true, true)
        }
        Ok((visual_pos, _)) if visual_pos.row + scrolloff_bottom >= vertical_viewport_end => {
            (true, false)
        }
        Ok((_, _)) => (false, false),
        Err(crate::position::VisualOffsetError::PosBeforeAnchorRow) => (true, true),
        Err(crate::position::VisualOffsetError::PosAfterMaxRow) => (true, false),
    };

    if new_anchor {
        let v_off = if at_top {
            scrolloff_top as isize
        } else {
            area.height as isize - scrolloff_bottom as isize - 1
        };
        (view_pos.anchor, view_pos.vertical_offset) =
            char_idx_at_visual_offset(doc, cursor, -v_off, 0, text_fmt, annotations);
    }

    if text_fmt.soft_wrap {
        view_pos.horizontal_offset = 0;
    } else {
        let col = off
            .unwrap_or_else(|_| {
                visual_offset_from_block(doc, view_pos.anchor, cursor, text_fmt, annotations)
            })
            .0
            .col;
        let last_col = view_pos.horizontal_offset + area.width.saturating_sub(1) as usize;
        if col > last_col.saturating_sub(scrolloff_right) {
            view_pos.horizontal_offset += col - last_col.saturating_sub(scrolloff_right);
        } else if col < view_pos.horizontal_offset + scrolloff_left {
            view_pos.horizontal_offset = col.saturating_sub(scrolloff_left);
        }
    }

    view_pos
}

impl Renderable for Document {
    fn render(&mut self, area: Rect, buf: &mut TuiBuffer, ctx: &RenderContext) {
        self.render_with_config(
            area,
            buf,
            ctx.config(),
            ctx.runtime().theme(),
            ctx.runtime().syntax_loader(),
        );
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
}
