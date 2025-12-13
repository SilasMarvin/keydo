use std::sync::Arc;

use parking_lot::RwLock;
use ratatui::layout::Position;
use ratatui::layout::Rect;
use unicode_width::UnicodeWidthChar;

use crate::term::InputResult;
use crate::term::TerminalInput;
use crate::tui::widget::KeydoWidget;
use crate::tui::widget::WidgetEventContext;
use crate::tui::widget::WidgetRenderContext;
use crate::tui::widget::cursor::Cursor;
use crate::tui::widget::cursor::CursorStyle;

// Constants
const TAB_SIZE: u16 = 4;

pub struct Editor {
    buffer: Arc<RwLock<crate::buffer::Buffer>>,
    scroll: Position, // (col_offset, row_offset)
    cursor_position: Position,
}

impl Editor {
    pub fn new(buffer: Arc<RwLock<crate::buffer::Buffer>>) -> Self {
        Self { buffer, scroll: Position::default(), cursor_position: Position::default() }
    }
}

impl KeydoWidget for Editor {
    fn render(
        &self,
        area: Rect,
        buf: &mut ratatui::buffer::Buffer,
        _ctx: &mut WidgetRenderContext,
    ) {
        // 1. Acquire Lock
        let buffer_guard = self.buffer.read();
        let rope = &buffer_guard.rope;

        // 2. Determine Viewport Bounds
        let Position { x: scroll_x, y: scroll_y } = self.scroll;
        let area_height = area.height as usize;
        let area_width = area.width as usize;
        let top_line = scroll_y as usize;

        // Bounds check: if scrolled past end of file, stop.
        if top_line >= rope.len_lines() {
            return;
        }

        // 3. Iterate Visible Lines Only
        // rope.lines_at is O(log N). We take only the number of lines that fit vertically.
        let lines_iter = rope.lines_at(top_line).take(area_height);

        for (i, line) in lines_iter.enumerate() {
            // Calculate screen Y position
            let term_y = area.y + i as u16;

            // X-Coordinate in the "Virtual" text space (handling tabs/width)
            let mut virtual_x: usize = 0;

            // Iterate characters in the line
            for ch in line.chars() {
                // Stop processing line if we are past the right edge of the screen
                if virtual_x >= (scroll_x as usize + area_width) {
                    break;
                }

                // Handle Line Endings (Ropey includes \n in the line slice)
                if ch == '\n' || ch == '\r' {
                    break;
                }

                // Determine visual width of the character
                let width = if ch == '\t' {
                    (TAB_SIZE as usize) - (virtual_x % (TAB_SIZE as usize))
                } else {
                    ch.width().unwrap_or(0)
                };

                // If the character has no width (control chars), skip drawing but keep processing
                if width == 0 {
                    continue;
                }

                // 4. Horizontal Scissoring & Drawing
                // Check if the current character (or any part of it) is visible horizontally
                let char_start_x = virtual_x;
                let char_end_x = virtual_x + width;

                // If the character ends after the scroll offset, it might be visible
                if char_end_x > scroll_x as usize {
                    // We need to render this character (or the spaces for a tab)
                    if ch == '\t' {
                        // Render spaces for tab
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
                        // Render normal character
                        // Calculate where the character starts relative to the viewport
                        // We cast to isize to handle cases where a wide char starts *before*
                        // scroll_x but ends *after* it.
                        let rel_x = char_start_x as isize - scroll_x as isize;

                        // Ratatui safety check: Ensure we don't draw outside area
                        if rel_x >= 0 {
                            let term_x = area.x + rel_x as u16;

                            // Check if the wide character fits in the remaining width
                            if term_x + (width as u16) <= area.right() {
                                buf.cell_mut((term_x, term_y))
                                    .unwrap()
                                    .set_symbol(ch.to_string().as_str());
                            }
                        } else if rel_x + (width as isize) > 0 {
                            // Edge Case: A double-width character is partially scrolled off to the
                            // left. We usually render a space or
                            // partial symbol here to avoid rendering artifacts.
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

    fn cursor(&self, _area: Rect) -> Option<Cursor> {
        Some(Cursor::new(self.cursor_position).style(CursorStyle::Block).blink(true))
    }

    fn handle_input(
        &mut self,
        _input: &TerminalInput,
        _ctx: &mut WidgetEventContext,
    ) -> InputResult {
        self.cursor_position.x += 1;
        self.cursor_position.y += 1;

        InputResult::Handled
    }
}
