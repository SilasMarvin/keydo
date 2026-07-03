use keydo_core::input::TextInputMapper;
use keydo_core::mode::Mode;
use keydo_core::mode::ModeId;
use keydo_core::mode::register_mode;
use keydo_core::plugin::Plugin;
use keydo_core::term::TerminalInput;
use keydo_core::tui::widget::editor::Editor;
use keydo_core::tui::widget::editor::movement::EditorInputContext;
use keydo_core::tui::widget::editor::movement::EditorMovement;
use keydo_core::tui::widget::editor::movement::EditorMovementFactory;
use keydo_core::tui::widget::editor::movement::EditorView;
use keydo_core::tui::widget::editor::movement::MovementOutcome;
use keydo_core::tui::widget::editor::movement::PreparedEdit;

pub mod actions;

pub struct EditorNormal;

register_mode! {
    EditorNormal {
        const ID: &'static str = "keydo_simple_movement.editor.normal";
        const TITLE: &'static str = "Editor Normal";
        const DESCRIPTION: &'static str = "Default editing mode with simple cursor movement.";
        type Widget = Editor;
    }
}

pub struct SimpleMovementFactory;

impl EditorMovementFactory for SimpleMovementFactory {
    fn create(&self) -> Box<dyn EditorMovement> {
        Box::new(SimpleMovement::default())
    }

    fn default_mode(&self) -> ModeId {
        EditorNormal::ID.into()
    }
}

pub struct SimpleMovement {
    mapper: TextInputMapper,
}

impl Default for SimpleMovement {
    fn default() -> Self {
        Self { mapper: TextInputMapper::default() }
    }
}

impl EditorMovement for SimpleMovement {
    fn handle_input(
        &mut self,
        input: &TerminalInput,
        view: EditorView<'_>,
        ctx: &EditorInputContext<'_>,
    ) -> Option<MovementOutcome> {
        // Cursor movement is handled via bound actions; this only processes text input.
        if let Some(intent) = self.mapper.map(input) {
            let allow_coalescing = intent.allow_coalescing();
            if let Some(txn) =
                intent.to_transaction(view.rope, view.selection, (&ctx.config().editor).into())
            {
                return Some(MovementOutcome::Edit(
                    PreparedEdit::new(txn, view.revision, view.epoch)
                        .with_coalescing(allow_coalescing),
                ));
            }
        }
        None
    }

    fn cursor_style(&self, _mode: &ModeId) -> keydo_core::tui::widget::cursor::CursorStyle {
        keydo_core::tui::widget::cursor::CursorStyle::Bar
    }
}

pub struct SimpleMovementPlugin;

impl Plugin for SimpleMovementPlugin {}
