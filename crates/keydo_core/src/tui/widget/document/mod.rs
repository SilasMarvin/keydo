use std::sync::Arc;

use parking_lot::RwLock;
use ratatui::buffer::Buffer as TuiBuffer;
use ratatui::layout::Position;
use ratatui::layout::Rect;
use ropey::Rope;
use ropey::RopeSlice;
use url::Url;

use crate::dispatch::DispatchBus;
use crate::graphemes::Grapheme;
use crate::line_ending::NATIVE_LINE_ENDING;
use crate::line_ending::auto_detect_line_ending;
use crate::position::char_idx_at_visual_offset;
use crate::position::visual_offset_from_anchor;
use crate::position::visual_offset_from_block;
use crate::selection::Selection;
use crate::settings::GlobalSettings;
use crate::tui::widget::RenderContext;
use crate::tui::widget::RenderWidget;
use crate::tui::widget::document::formatter::DocumentFormatter;
use crate::tui::widget::document::formatter::TextFormat;
use crate::tui::widget::document::text_annotation::TextAnnotations;

pub mod formatter;
pub mod save;
pub mod text_annotation;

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

    pub fn cursor_position(&self, area: Rect, settings: &GlobalSettings) -> Option<Position> {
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

        Some(Position { x: area.x + visual_pos.col as u16, y: area.y + visual_pos.row as u16 })
    }

    pub fn render_with_settings(
        &mut self,
        area: Rect,
        buf: &mut TuiBuffer,
        settings: &GlobalSettings,
    ) {
        let buffer_guard = self.buffer.read();
        let rope = &buffer_guard.rope;

        let scrolloff = settings.editor.scrolloff as usize;

        let doc = rope.slice(..);
        let text_fmt = TextFormat::from_settings(&settings.editor, None, area.width, None);
        let annotations = TextAnnotations::default();

        self.state.last_area = Some(area);
        self.state.tab_size = settings.editor.tab_width.max(1);
        self.state.scrolloff = settings.editor.scrolloff;

        let cursor = self.cursor_char(doc);
        let view_pos = self.state.view_position;
        self.state.view_position =
            updated_view_position(view_pos, cursor, doc, area, &text_fmt, &annotations, scrolloff);
        self.render_text(area, buf, doc, &text_fmt, &annotations);
    }

    fn cursor_char(&self, doc: RopeSlice<'_>) -> usize {
        self.selection.primary().cursor(doc)
    }

    fn render_text(
        &self,
        area: Rect,
        buf: &mut TuiBuffer,
        doc: RopeSlice<'_>,
        text_fmt: &TextFormat,
        annotations: &TextAnnotations,
    ) {
        let view_pos = self.state.view_position;
        let row_off =
            visual_offset_from_block(doc, view_pos.anchor, view_pos.anchor, text_fmt, annotations)
                .0
                .row;
        let mut formatter =
            DocumentFormatter::new_at_prev_checkpoint(doc, text_fmt, annotations, view_pos.anchor);
        let max_row = view_pos.vertical_offset + area.height as usize;

        while let Some(mut grapheme) = formatter.next() {
            if grapheme.visual_pos.row < row_off {
                continue;
            }
            grapheme.visual_pos.row -= row_off;
            if grapheme.visual_pos.row < view_pos.vertical_offset {
                continue;
            }
            if grapheme.visual_pos.row >= max_row {
                break;
            }

            let row_in_view = grapheme.visual_pos.row - view_pos.vertical_offset;
            let col = grapheme.visual_pos.col;
            let width = grapheme.width();
            let col_in_view = col as isize - view_pos.horizontal_offset as isize;

            match grapheme.raw {
                Grapheme::Tab { width } => {
                    for k in 0..width {
                        let space_col = col + k;
                        let space_in_view =
                            space_col as isize - view_pos.horizontal_offset as isize;
                        if space_in_view < 0 || space_in_view >= area.width as isize {
                            continue;
                        }
                        let term_x = area.x + space_in_view as u16;
                        let term_y = area.y + row_in_view as u16;
                        buf.cell_mut((term_x, term_y)).unwrap().set_symbol(" ");
                    }
                }
                _ => {
                    if col_in_view >= 0 {
                        let term_x = area.x + col_in_view as u16;
                        if term_x + width as u16 <= area.right() {
                            let term_y = area.y + row_in_view as u16;
                            let symbol = grapheme.raw.to_string();
                            buf.cell_mut((term_x, term_y)).unwrap().set_symbol(&symbol);
                        }
                    } else if col_in_view < 0 && col_in_view + width as isize > 0 {
                        let term_x = area.x;
                        let term_y = area.y + row_in_view as u16;
                        buf.cell_mut((term_x, term_y)).unwrap().set_symbol(" ");
                    }
                }
            }
        }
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
        self.render_with_settings(area, buf, ctx.settings());
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
}
