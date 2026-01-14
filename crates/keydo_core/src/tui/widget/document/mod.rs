use std::sync::Arc;

use parking_lot::RwLock;
use ratatui::buffer::Buffer as TuiBuffer;
use ratatui::layout::Rect;
use ratatui::style::Style;
use ropey::Rope;
use ropey::RopeSlice;
use url::Url;

use crate::dispatch::DispatchBus;
use crate::line_ending::NATIVE_LINE_ENDING;
use crate::line_ending::auto_detect_line_ending;
use crate::position::char_idx_at_visual_offset;
use crate::position::visual_offset_from_anchor;
use crate::position::visual_offset_from_block;
use crate::selection::Selection;
use crate::settings::GlobalSettings;
use crate::theme::Theme;
use crate::tui::widget::RenderContext;
use crate::tui::widget::RenderWidget;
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

    pub fn from_rope(url: Url, rope: Rope) -> Self {
        let line_ending = auto_detect_line_ending(&rope).unwrap_or(NATIVE_LINE_ENDING);
        let buffer = crate::buffer::Buffer {
            id: rand::random(),
            url,
            rope,
            line_ending,
            exists: false,
            last_saved_time: None,
        };
        Self::new(Arc::new(RwLock::new(buffer)))
    }

    pub fn save_buffer(&self, dispatch: DispatchBus) {
        save::save_buffer(Arc::clone(&self.buffer), dispatch);
    }

    pub fn cursor_position(
        &self,
        area: Rect,
        settings: &GlobalSettings,
    ) -> Option<ratatui::layout::Position> {
        if area.width == 0 || area.height == 0 {
            return None;
        }

        let buffer_guard = self.buffer.read();
        let rope = &buffer_guard.rope;
        let doc = rope.slice(..);

        let text_fmt = TextFormat::from_settings(&settings.editor, None, area.width, None);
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

    pub fn render_with_settings(
        &mut self,
        area: Rect,
        buf: &mut TuiBuffer,
        settings: &GlobalSettings,
        theme: &Theme,
    ) {
        let buffer_guard = self.buffer.read();
        let rope = &buffer_guard.rope;

        let scrolloff = settings.editor.scrolloff as usize;

        let doc = rope.slice(..);
        let text_fmt = TextFormat::from_settings(&settings.editor, None, area.width, None);
        let annotations = TextAnnotations::default();

        self.state.last_area = Some(area);
        self.state.tab_size = settings.editor.indent_width.max(1);
        self.state.scrolloff = settings.editor.scrolloff;

        let cursor = self.cursor_char(doc);
        let view_pos = self.state.view_position;

        self.state.view_position =
            updated_view_position(view_pos, cursor, doc, area, &text_fmt, &annotations, scrolloff);

        let text_renderer = TextRenderer::new(
            buf,
            theme,
            &settings.editor,
            crate::position::Position::new(view_pos.vertical_offset, view_pos.horizontal_offset),
            area,
        );
        self.render_text(area, text_renderer, doc, &text_fmt, &annotations, theme);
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

        let mut last_line_pos =
            LinePos { first_visual_line: false, doc_line: usize::MAX, visual_line: u16::MAX };
        let max_row = view_pos.vertical_offset + area.height as usize;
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

            let grapheme_style = if let GraphemeSource::VirtualText { highlight } = grapheme.source
            {
                let mut style = text_renderer.text_style;
                if let Some(highlight) = highlight {
                    style = style.patch(theme.highlight(highlight.0));
                }
                GraphemeStyle { syntax_style: style, overlay_style: Style::default() }
            } else {
                // GraphemeStyle {
                //     syntax_style: syntax_style_span.0,
                //     overlay_style: overlay_style_span.0,
                // }
                GraphemeStyle { syntax_style: Style::default(), overlay_style: Style::default() }
            };

            decorations.decorate_grapheme(&mut text_renderer, &grapheme);

            let is_virtual = grapheme.is_virtual();
            text_renderer.draw_grapheme(
                grapheme.raw,
                grapheme_style,
                is_virtual,
                &mut last_line_indent_level,
                &mut is_in_indent_area,
                grapheme.visual_pos,
            );
        }

        text_renderer.draw_indent_guides(last_line_indent_level, last_line_pos.visual_line);
        decorations.render_virtual_lines(&mut text_renderer, last_line_pos, last_line_end);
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

impl RenderWidget for Document {
    fn render(&mut self, area: Rect, buf: &mut TuiBuffer, ctx: &RenderContext) {
        self.render_with_settings(area, buf, ctx.settings(), ctx.runtime().theme());
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
}
