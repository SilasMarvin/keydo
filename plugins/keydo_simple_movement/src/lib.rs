use keydo_core::context::Ctx;
use keydo_core::context::InWindow;
use keydo_core::input::TextInputMapper;
use keydo_core::mode::Mode;
use keydo_core::mode::ModeId;
use keydo_core::plugin::Plugin;
use keydo_core::register_mode;
use keydo_core::term::TerminalInput;
use keydo_core::tui::widget::editor::Editor;
use keydo_core::tui::widget::editor::movement::EditorMovement;
use keydo_core::tui::widget::editor::movement::EditorMovementFactory;
use keydo_core::tui::widget::editor::movement::EditorView;
use keydo_core::tui::widget::editor::movement::MovementOutcome;

pub mod actions;

pub struct EditorNormal;

impl Mode for EditorNormal {
    const ID: &'static str = "keydo_simple_movement.editor.normal";
    const TITLE: &'static str = "Editor Normal";
    const DESCRIPTION: &'static str = "Default editing mode with simple cursor movement.";
    type Widget = Editor;
}

register_mode!(EditorNormal);

pub struct SimpleMovementFactory;

impl EditorMovementFactory for SimpleMovementFactory {
    fn create(&self) -> Box<dyn EditorMovement> {
        Box::new(SimpleMovement::default())
    }

    fn default_mode(&self) -> ModeId {
        ModeId::of::<EditorNormal>()
    }
}

#[derive(Default)]
pub struct SimpleMovement {
    mapper: TextInputMapper,
}

impl EditorMovement for SimpleMovement {
    fn handle_input(
        &mut self,
        input: &TerminalInput,
        view: EditorView<'_>,
        _mode: ModeId,
        ctx: Ctx<'_, InWindow>,
    ) -> Option<MovementOutcome> {
        // Cursor movement is handled via bound actions; this only processes text input.
        let intent = self.mapper.map(input)?;
        let insert = view.insert_config(&ctx.config().editor);
        let txn = intent.to_transaction(view.rope, view.selection, insert)?;
        Some(MovementOutcome::Edit(view.prepare(txn, &intent)))
    }

    fn cursor_style(&self, _mode: &ModeId) -> keydo_core::tui::widget::cursor::CursorStyle {
        keydo_core::tui::widget::cursor::CursorStyle::Bar
    }
}

pub struct SimpleMovementPlugin;

impl Plugin for SimpleMovementPlugin {
    type Requires = ();
}
