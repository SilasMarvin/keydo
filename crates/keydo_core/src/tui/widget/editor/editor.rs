use std::sync::Arc;

use parking_lot::RwLock;
use ratatui::layout::Rect;

use crate::context::ExecutionContext;
use crate::input::apply_transaction;
use crate::mode::ModeId;
use crate::term::InputResult;
use crate::term::TerminalInput;
use crate::tui::widget::FocusRenderContext;
use crate::tui::widget::FocusWidget;
use crate::tui::widget::InputContext;
use crate::tui::widget::cursor::Cursor;
use crate::tui::widget::document::Document;
use crate::tui::widget::editor::movement::EditorInputContext;
use crate::tui::widget::editor::movement::EditorMovement;
use crate::tui::widget::editor::movement::EditorMovementFactory;
use crate::tui::widget::editor::movement::EditorView;
use crate::tui::widget::editor::movement::MovementOutcome;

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
    pub document: Document,
    pub movement: Box<dyn EditorMovement>,
}

impl Editor {
    pub fn new(
        buffer: Arc<RwLock<crate::buffer::Buffer>>,
        movement: Box<dyn EditorMovement>,
    ) -> Self {
        Self { document: Document::new(buffer), movement }
    }
}

impl FocusWidget for Editor {
    fn render(&mut self, area: Rect, buf: &mut ratatui::buffer::Buffer, ctx: &FocusRenderContext) {
        self.document.render_with_settings(area, buf, ctx.settings(), ctx.runtime().theme());
    }

    fn cursor(&self, area: Rect, ctx: &FocusRenderContext) -> Option<Cursor> {
        let position = self.document.cursor_position(area, ctx.settings())?;
        let active = ctx.current_widget();
        let style = self.movement.cursor_style(&active.mode);

        Some(Cursor::new(position).style(style))
    }

    fn handle_input(&mut self, input: &TerminalInput, ctx: &mut InputContext) -> InputResult {
        let mut buffer_guard = self.document.buffer.write();
        let outcome = {
            let view = EditorView {
                rope: &buffer_guard.rope,
                selection: &self.document.selection,
                line_ending: buffer_guard.line_ending,
            };
            let input_ctx = EditorInputContext::new(ctx.settings());
            self.movement.handle_input(input, view, &input_ctx)
        };
        let Some(outcome) = outcome else { return InputResult::Handled };

        match outcome {
            MovementOutcome::Edit(txn) => {
                apply_transaction(&mut buffer_guard.rope, &mut self.document.selection, txn);
            }
            MovementOutcome::Move(selection) => {
                self.document.selection = selection;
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
