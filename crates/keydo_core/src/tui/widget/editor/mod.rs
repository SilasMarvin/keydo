use std::sync::Arc;

use parking_lot::RwLock;
use ratatui::layout::Position;
use ratatui::layout::Rect;
use ropey::RopeSlice;
use unicode_width::UnicodeWidthChar;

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
    buffer: Arc<RwLock<crate::buffer::Buffer>>,
    movement: Box<dyn EditorMovement>,
    scroll: Position, // (col_offset, row_offset)
    selection: Selection,
}

impl Editor {
    pub fn new(
        buffer: Arc<RwLock<crate::buffer::Buffer>>,
        movement: Box<dyn EditorMovement>,
    ) -> Self {
        Self { buffer, movement, scroll: Position::default(), selection: Selection::point(0) }
    }

    fn cursor_char(&self, doc: RopeSlice<'_>) -> usize {
        self.selection.primary().cursor(doc)
    }
}

impl KeydoWidget for Editor {
    fn render(&self, area: Rect, buf: &mut ratatui::buffer::Buffer, ctx: &mut WidgetRenderContext) {
        let buffer_guard = self.buffer.read();
        let rope = &buffer_guard.rope;

        let tab_size = ctx.settings.tab_size.max(1) as usize;

        let Position { x: scroll_x, y: scroll_y } = self.scroll;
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

        let cursor = self.cursor_char(doc);
        let line = doc.char_to_line(cursor);
        let col = cursor - doc.line_to_char(line);

        let screen_x = area.x + (col.saturating_sub(self.scroll.x as usize) as u16);
        let screen_y = area.y + (line.saturating_sub(self.scroll.y as usize) as u16);

        Some(
            Cursor::new(Position { x: screen_x, y: screen_y })
                .style(CursorStyle::Block)
                .blink(true),
        )
    }

    fn handle_input(
        &mut self,
        input: &TerminalInput,
        _ctx: &mut WidgetEventContext,
    ) -> InputResult {
        let mut buffer_guard = self.buffer.write();
        let txn = {
            let doc = buffer_guard.rope.slice(..);
            let view = EditorView { doc, selection: &self.selection };
            self.movement.handle_input(input, view)
        };
        let Some(txn) = txn else { return InputResult::Handled };
        apply_transaction(&mut buffer_guard.rope, &mut self.selection, txn);

        InputResult::Handled
    }
}

fn apply_transaction(doc: &mut ropey::Rope, selection: &mut Selection, txn: Transaction) {
    let _ = txn.apply(doc);
    if let Some(new_selection) = txn.selection() {
        *selection = new_selection.clone();
    } else {
        *selection = selection.clone().map(txn.changes());
    }
}
