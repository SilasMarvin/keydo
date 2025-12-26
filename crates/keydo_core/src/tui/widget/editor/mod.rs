use std::sync::Arc;

use keydo_stdx::rope::RopeSliceExt;
use parking_lot::RwLock;
use ratatui::layout::Position;
use ratatui::layout::Rect;
use ropey::RopeSlice;
use unicode_width::UnicodeWidthChar;

use crate::context::ExecutionContext;
use crate::dispatch::DispatchBus;
use crate::graphemes::Grapheme;
use crate::input::apply_transaction;
use crate::mode::ModeId;
use crate::selection::Selection;
use crate::term::InputResult;
use crate::term::TerminalInput;
use crate::tui::widget::FocusRenderContext;
use crate::tui::widget::FocusWidget;
use crate::tui::widget::InputContext;
use crate::tui::widget::cursor::Cursor;
use crate::tui::widget::editor::movement::EditorInputContext;
use crate::tui::widget::editor::movement::EditorMovement;
use crate::tui::widget::editor::movement::EditorMovementFactory;
use crate::tui::widget::editor::movement::EditorView;
use crate::tui::widget::editor::movement::MovementOutcome;

pub mod builtin_movements;
pub mod movement;
pub mod save;
pub mod utils;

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
        _ctx: &EditorInputContext<'_>,
    ) -> Option<MovementOutcome> {
        None
    }
}

pub struct Editor {
    pub buffer: Arc<RwLock<crate::buffer::Buffer>>,
    pub movement: Box<dyn EditorMovement>,
    pub state: EditorState,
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
            state: EditorState {
                scroll: Position::default(),
                last_area: None,
                tab_size: 4,
                scrolloff: 3,
            },
            selection: Selection::point(0),
        }
    }

    pub fn save_buffer(&self, dispatch: DispatchBus) {
        save::save_buffer(Arc::clone(&self.buffer), dispatch);
    }

    fn cursor_char(&self, doc: RopeSlice<'_>) -> usize {
        self.selection.primary().cursor(doc)
    }

    fn cursor_metrics(&self, doc: RopeSlice<'_>, tab_size: usize) -> (usize, usize) {
        let cursor = self.cursor_char(doc);
        let line = doc.char_to_line(cursor);
        let line_start = doc.line_to_char(line);

        let mut virtual_col: usize = 0;
        for g in doc.slice(line_start..cursor).graphemes() {
            let grapheme = Grapheme::new(g.to_string().into(), virtual_col, tab_size as u16);
            virtual_col += grapheme.width();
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

impl FocusWidget for Editor {
    fn render(&mut self, area: Rect, buf: &mut ratatui::buffer::Buffer, ctx: &FocusRenderContext) {
        // TODO: Can we use the more established primatives in keydo_core from graphemes or
        // line_endings

        let buffer_guard = self.buffer.read();
        let rope = &buffer_guard.rope;

        let tab_size = ctx.settings().editor.tab_width.max(1) as usize;
        let scrolloff = ctx.settings().editor.scrolloff as usize;

        let doc = rope.slice(..);
        let (cursor_line, cursor_col) = self.cursor_metrics(doc, tab_size);
        let doc_lines = doc.len_lines();

        let scroll = {
            let state = &mut self.state;
            state.last_area = Some(area);
            state.tab_size = ctx.settings().editor.tab_width.max(1);
            state.scrolloff = ctx.settings().editor.scrolloff;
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

        for (i, _line_slice) in lines_iter.enumerate() {
            let term_y = area.y + i as u16;
            let mut virtual_x: usize = 0;

            let line_idx = top_line + i;
            let line = crate::line_ending::line_without_line_ending(&doc, line_idx);

            for ch in line.chars() {
                if virtual_x >= (scroll_x as usize + area_width) {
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

    fn cursor(&self, area: Rect, ctx: &FocusRenderContext) -> Option<Cursor> {
        let buffer_guard = self.buffer.read();
        let rope = &buffer_guard.rope;
        let doc = rope.slice(..);

        let (tab_size, scrolloff) = {
            let state = &self.state;
            (state.tab_size.max(1) as usize, state.scrolloff as usize)
        };

        let (line, col) = self.cursor_metrics(doc, tab_size);
        // Recompute scroll locally using stored state; do not mutate state here because `cursor`
        // takes `&self`.
        let mut scroll = self.state.scroll;
        Self::enforce_scroll(&mut scroll, area, doc.len_lines(), line, col, scrolloff);

        let screen_x = area.x + (col.saturating_sub(scroll.x as usize) as u16);
        let screen_y = area.y + (line.saturating_sub(scroll.y as usize) as u16);

        let active = ctx.current_widget();
        let style = self.movement.cursor_style(&active.mode);

        Some(Cursor::new(Position { x: screen_x, y: screen_y }).style(style))
    }

    fn handle_input(&mut self, input: &TerminalInput, ctx: &mut InputContext) -> InputResult {
        let mut buffer_guard = self.buffer.write();
        let outcome = {
            let view = EditorView {
                rope: &buffer_guard.rope,
                selection: &self.selection,
                line_ending: buffer_guard.line_ending,
            };
            let input_ctx = EditorInputContext::new(ctx.settings());
            self.movement.handle_input(input, view, &input_ctx)
        };
        let Some(outcome) = outcome else { return InputResult::Handled };

        match outcome {
            MovementOutcome::Edit(txn) => {
                apply_transaction(&mut buffer_guard.rope, &mut self.selection, txn);
            }
            MovementOutcome::Move(selection) => {
                self.selection = selection;
            }
        }

        InputResult::Handled
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
}
