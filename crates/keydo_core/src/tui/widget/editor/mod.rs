use std::sync::Arc;

use parking_lot::RwLock;
use ratatui::layout::Position;
use ratatui::layout::Rect;
use ropey::RopeSlice;
use unicode_width::UnicodeWidthChar;

use crate::mode::ModeId;
use crate::selection::Selection;
use crate::term::InputResult;
use crate::term::TerminalInput;
use crate::transaction::Transaction;
use crate::tui::widget::KeydoWidget;
use crate::tui::widget::WidgetEventContext;
use crate::tui::widget::WidgetRenderContext;
use crate::tui::widget::cursor::Cursor;
use crate::tui::widget::cursor::CursorStyle;
use crate::tui::widget::editor::movement::EditorMovement;
use crate::tui::widget::editor::movement::EditorMovementFactory;
use crate::tui::widget::editor::movement::EditorView;

pub mod movement;

pub struct NoopEditorMovementFactory;

impl EditorMovementFactory for NoopEditorMovementFactory {
    fn create(&self) -> Box<dyn EditorMovement> {
        Box::new(NoopEditorMovement)
    }

    fn default_mode(&self) -> ModeId {
        ModeId::new("core.editor.normal")
    }
}

struct NoopEditorMovement;

impl EditorMovement for NoopEditorMovement {
    fn handle_input(
        &mut self,
        _input: &TerminalInput,
        _view: EditorView<'_>,
    ) -> Option<Transaction> {
        None
    }
}

pub struct Editor {
    pub buffer: Arc<RwLock<crate::buffer::Buffer>>,
    pub movement: Box<dyn EditorMovement>,
    pub state: RwLock<EditorState>,
    pub selection: Selection,
}

#[derive(Debug, Clone, Copy)]
pub struct EditorState {
    pub scroll: Position, // (col_offset, row_offset)
    pub last_area: Option<Rect>,
    pub tab_size: u16,
    pub scrolloff: u16,
}

impl Editor {
    pub fn new(
        buffer: Arc<RwLock<crate::buffer::Buffer>>,
        movement: Box<dyn EditorMovement>,
    ) -> Self {
        Self {
            buffer,
            movement,
            state: RwLock::new(EditorState {
                scroll: Position::default(),
                last_area: None,
                tab_size: 4,
                scrolloff: 3,
            }),
            selection: Selection::point(0),
        }
    }

    fn cursor_char(&self, doc: RopeSlice<'_>) -> usize {
        self.selection.primary().cursor(doc)
    }

    fn cursor_metrics(&self, doc: RopeSlice<'_>, tab_size: usize) -> (usize, usize) {
        let cursor = self.cursor_char(doc);
        let line = doc.char_to_line(cursor);
        let line_start = doc.line_to_char(line);

        let mut virtual_col: usize = 0;
        for ch in doc.slice(line_start..cursor).chars() {
            if ch == '\n' || ch == '\r' {
                break;
            }

            let width = if ch == '\t' {
                tab_size - (virtual_col % tab_size)
            } else {
                ch.width().unwrap_or(0)
            };

            if width == 0 {
                continue;
            }

            virtual_col += width;
        }

        (line, virtual_col)
    }

    fn enforce_scroll(
        scroll: &mut Position,
        area: Rect,
        doc_lines: usize,
        cursor_line: usize,
        cursor_col: usize,
        scrolloff: usize,
    ) {
        let view_height = area.height as usize;
        let view_width = area.width as usize;

        if view_height == 0 || view_width == 0 || doc_lines == 0 {
            *scroll = Position::default();
            return;
        }

        let effective_scrolloff = scrolloff.min(view_height.saturating_sub(1) / 2);

        let mut scroll_y = scroll.y as usize;
        let view_bottom = scroll_y + view_height.saturating_sub(1);

        let cursor_min = cursor_line.saturating_sub(effective_scrolloff);
        let cursor_max = cursor_line.saturating_add(effective_scrolloff);

        if cursor_min < scroll_y {
            scroll_y = cursor_min;
        } else if cursor_max > view_bottom {
            scroll_y = cursor_max.saturating_add(1).saturating_sub(view_height);
        }

        let max_top_line = doc_lines.saturating_sub(view_height);
        scroll_y = scroll_y.min(max_top_line);

        let mut scroll_x = scroll.x as usize;
        if cursor_col < scroll_x {
            scroll_x = cursor_col;
        } else {
            let view_right = scroll_x + view_width.saturating_sub(1);
            if cursor_col > view_right {
                scroll_x = cursor_col.saturating_add(1).saturating_sub(view_width);
            }
        }

        scroll.x = scroll_x.min(u16::MAX as usize) as u16;
        scroll.y = scroll_y.min(u16::MAX as usize) as u16;
    }
}

impl KeydoWidget for Editor {
    fn render(
        &mut self,
        area: Rect,
        buf: &mut ratatui::buffer::Buffer,
        ctx: &mut WidgetRenderContext,
    ) {
        // TODO: Can we use the more established primatives in keydo_core from graphemes or
        // line_endings

        let buffer_guard = self.buffer.read();
        let rope = &buffer_guard.rope;

        let tab_size = ctx.settings.editor.tab_size.max(1) as usize;
        let scrolloff = ctx.settings.editor.scrolloff as usize;

        let doc = rope.slice(..);
        let (cursor_line, cursor_col) = self.cursor_metrics(doc, tab_size);
        let doc_lines = doc.len_lines();

        let scroll = {
            let mut state = self.state.write();
            state.last_area = Some(area);
            state.tab_size = ctx.settings.editor.tab_size.max(1);
            state.scrolloff = ctx.settings.editor.scrolloff;
            Self::enforce_scroll(
                &mut state.scroll,
                area,
                doc_lines,
                cursor_line,
                cursor_col,
                scrolloff,
            );
            state.scroll
        };

        let Position { x: scroll_x, y: scroll_y } = scroll;
        let area_height = area.height as usize;
        let area_width = area.width as usize;
        let top_line = scroll_y as usize;

        if top_line >= rope.len_lines() {
            return;
        }

        let lines_iter = rope.lines_at(top_line).take(area_height);

        for (i, line) in lines_iter.enumerate() {
            let term_y = area.y + i as u16;
            let mut virtual_x: usize = 0;

            for ch in line.chars() {
                if virtual_x >= (scroll_x as usize + area_width) {
                    break;
                }

                if ch == '\n' || ch == '\r' {
                    break;
                }

                let width = if ch == '\t' {
                    tab_size - (virtual_x % tab_size)
                } else {
                    ch.width().unwrap_or(0)
                };

                if width == 0 {
                    continue;
                }

                let char_start_x = virtual_x;
                let char_end_x = virtual_x + width;

                if char_end_x > scroll_x as usize {
                    if ch == '\t' {
                        for k in 0..width {
                            let space_pos = char_start_x + k;
                            if space_pos >= scroll_x as usize {
                                let term_x = area.x + (space_pos as u16 - scroll_x);
                                if term_x < area.right() {
                                    buf.cell_mut((term_x, term_y)).unwrap().set_symbol(" ");
                                }
                            }
                        }
                    } else {
                        let rel_x = char_start_x as isize - scroll_x as isize;

                        if rel_x >= 0 {
                            let term_x = area.x + rel_x as u16;
                            if term_x + (width as u16) <= area.right() {
                                buf.cell_mut((term_x, term_y))
                                    .unwrap()
                                    .set_symbol(ch.to_string().as_str());
                            }
                        } else if rel_x + (width as isize) > 0 {
                            let term_x = area.x;
                            buf.cell_mut((term_x, term_y)).unwrap().set_symbol(" ");
                        }
                    }
                }

                virtual_x += width;
            }
        }
    }

    fn is_focusable(&self) -> bool {
        true
    }

    fn cursor(&self, area: Rect) -> Option<Cursor> {
        let buffer_guard = self.buffer.read();
        let rope = &buffer_guard.rope;
        let doc = rope.slice(..);

        let (tab_size, scrolloff) = {
            let state = self.state.read();
            (state.tab_size.max(1) as usize, state.scrolloff as usize)
        };

        let (line, col) = self.cursor_metrics(doc, tab_size);
        let scroll = {
            let mut state = self.state.write();
            state.last_area = Some(area);
            Self::enforce_scroll(&mut state.scroll, area, doc.len_lines(), line, col, scrolloff);
            state.scroll
        };

        let screen_x = area.x + (col.saturating_sub(scroll.x as usize) as u16);
        let screen_y = area.y + (line.saturating_sub(scroll.y as usize) as u16);

        Some(
            Cursor::new(Position { x: screen_x, y: screen_y })
                .style(CursorStyle::Block)
                .blink(true),
        )
    }

    fn handle_input(&mut self, input: &TerminalInput, ctx: &mut WidgetEventContext) -> InputResult {
        let mut buffer_guard = self.buffer.write();
        let txn = {
            let doc = buffer_guard.rope.slice(..);
            let view = EditorView { doc, selection: &self.selection };
            self.movement.handle_input(input, view)
        };
        let Some(txn) = txn else { return InputResult::Handled };
        apply_transaction(&mut buffer_guard.rope, &mut self.selection, txn);

        let tab_size = ctx.settings.editor.tab_size.max(1) as usize;
        let scrolloff = ctx.settings.editor.scrolloff as usize;

        let doc = buffer_guard.rope.slice(..);
        let doc_lines = doc.len_lines();
        let (cursor_line, cursor_col) = self.cursor_metrics(doc, tab_size);

        let last_area = self.state.read().last_area;
        if let Some(area) = last_area {
            let mut state = self.state.write();
            Self::enforce_scroll(
                &mut state.scroll,
                area,
                doc_lines,
                cursor_line,
                cursor_col,
                scrolloff,
            );
        }

        InputResult::Handled
    }
}

pub fn apply_transaction(doc: &mut ropey::Rope, selection: &mut Selection, txn: Transaction) {
    let _ = txn.apply(doc);
    if let Some(new_selection) = txn.selection() {
        *selection = new_selection.clone();
    } else {
        *selection = selection.clone().map(txn.changes());
    }
}
