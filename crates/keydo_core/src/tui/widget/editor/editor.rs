use std::sync::Arc;

use parking_lot::RwLock;
use ratatui::layout::Rect;

use crate::context::ExecutionContext;
use crate::input::apply_transaction;
use crate::mode::ModeId;
use crate::runtime::GlobalRuntime;
use crate::selection::Selection;
use crate::term::InputResult;
use crate::term::TerminalInput;
use crate::tui::widget::CurrentWidgetRenderContext;
use crate::tui::widget::Focusable;
use crate::tui::widget::InputContext;
use crate::tui::widget::RenderContext;
use crate::tui::widget::Renderable;
use crate::tui::widget::cursor::Cursor;
use crate::tui::widget::document::Document;
use crate::tui::widget::document::builder::DocumentBuilder;
use crate::tui::widget::document::gutter::GutterContext;
use crate::tui::widget::document::gutter::split_gutter_area;
use crate::tui::widget::editor::movement::EditorInputContext;
use crate::tui::widget::editor::movement::EditorMovement;
use crate::tui::widget::editor::movement::EditorMovementFactory;
use crate::tui::widget::editor::movement::EditorView;
use crate::tui::widget::editor::movement::MovementOutcome;
use crate::window::WindowOps;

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
        buffer: Arc<RwLock<crate::buffer::core::Buffer>>,
        movement: Box<dyn EditorMovement>,
    ) -> Self {
        Self { document: DocumentBuilder::new(buffer).build(), movement }
    }

    pub fn with_selection(
        buffer: Arc<RwLock<crate::buffer::core::Buffer>>,
        movement: Box<dyn EditorMovement>,
        selection: Selection,
    ) -> Self {
        let document =
            DocumentBuilder::new(buffer).selection(selection).center_on_selection().build();
        Self { document, movement }
    }

    /// Apply a text edit to the underlying buffer, updating the selection and
    /// the incremental syntax state. Used by the input path and by widget
    /// actions that edit text.
    ///
    /// Takes the buffer's write lock internally: callers must not hold any
    /// guard on `document.buffer` when calling this. Build the transaction in
    /// a scope that drops its read guard first.
    pub fn apply_edit(&mut self, txn: &crate::transaction::Transaction, runtime: &GlobalRuntime) {
        let mut buffer_guard = self.document.buffer.write();
        let edits =
            buffer_guard.language.as_ref().and_then(|state| state.syntax.as_ref()).map(|_| {
                crate::syntax::generate_input_edits(buffer_guard.rope.slice(..), txn.changes())
            });

        apply_transaction(&mut buffer_guard.rope, &mut self.document.selection, txn);

        if let Some(edits) = edits {
            let syntax = buffer_guard.language.as_mut().and_then(|state| state.syntax.take());
            if let Some(mut syntax) = syntax {
                let new_slice = buffer_guard.rope.slice(..);
                if let Err(err) = syntax.update(new_slice, &edits, runtime.syntax_loader()) {
                    tracing::error!("{err:?}");
                }
                if let Some(state) = buffer_guard.language.as_mut() {
                    state.syntax = Some(syntax);
                }
            }
        }
    }
}

impl Renderable for Editor {
    fn render(
        &mut self,
        area: Rect,
        buf: &mut ratatui::buffer::Buffer,
        ctx: &RenderContext,
        current_widget_context: CurrentWidgetRenderContext,
    ) {
        self.document.render_with_context(
            area,
            buf,
            ctx,
            current_widget_context.widget.get_mode().map(|mode| self.movement.cursor_style(&mode)),
        );
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
}

impl Focusable for Editor {
    fn cursor(&self, area: Rect, ctx: &RenderContext) -> Option<Cursor> {
        let buffer_guard = self.document.buffer.read();
        let rope = buffer_guard.rope.slice(..);
        let width_ctx = GutterContext {
            buffer_id: buffer_guard.id,
            rope,
            area,
            text_area: area,
            view_position: self.document.state.view_position,
            doc_line_count: rope.len_lines(),
            line_number_offset: buffer_guard.line_number_offset(),
            mode: ctx.snapshot().focused_widget.mode,
        };
        let gutter_width = ctx.gutters().begin_frame(ctx, &width_ctx).total_width().min(area.width);
        let (_gutter_area, text_area) = split_gutter_area(area, gutter_width);
        let position = self.document.cursor_position(text_area, ctx.config())?;
        let active = ctx.snapshot().focused_widget;
        let style = self.movement.cursor_style(&active.mode);

        Some(Cursor::new(position).style(style))
    }

    fn handle_input(&mut self, input: &TerminalInput, ctx: &mut InputContext) -> InputResult {
        // TODO: This is the wrong mode source for mouse input. Keys always
        // target the focused widget, but Window::handle_input routes mouse
        // events to the widget under the cursor after refocusing it, while
        // this snapshot predates that -- so on a mouse event this mode can
        // belong to a different widget. Harmless while the movement handlers
        // ignore mouse input, but if mouse selection lands the mode should be
        // threaded per-target from the dispatch site instead.
        let mode = ctx.window().focused_widget().mode;
        let outcome = {
            let buffer_guard = self.document.buffer.read();
            let view = EditorView {
                rope: &buffer_guard.rope,
                selection: &self.document.selection,
                line_ending: buffer_guard.line_ending,
            };
            let input_ctx = EditorInputContext::new(ctx.config().as_ref(), mode);
            self.movement.handle_input(input, view, &input_ctx)
        };
        let Some(outcome) = outcome else { return InputResult::Handled };

        match outcome {
            MovementOutcome::Edit(txn) => self.apply_edit(&txn, ctx.runtime()),
            MovementOutcome::Move(selection) => {
                self.document.selection = selection;
            }
        }

        InputResult::Handled
    }
}
