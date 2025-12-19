use keydo_core::input::TextInputMapper;
use keydo_core::mode::Mode;
use keydo_core::mode::ModeId;
use keydo_core::plugin::Plugin;
use keydo_core::term::TerminalInput;
use keydo_core::tui::widget::editor::Editor;
use keydo_core::tui::widget::editor::movement::EditorMovement;
use keydo_core::tui::widget::editor::movement::EditorMovementFactory;
use keydo_core::tui::widget::editor::movement::EditorView;
use keydo_core::tui::widget::editor::movement::MovementOutcome;

pub mod actions;

use crate::actions::MoveCharLeft;
use crate::actions::MoveCharRight;
use crate::actions::MoveLineDown;
use crate::actions::MoveLineUp;
use crate::actions::move_char_left;
use crate::actions::move_char_right;
use crate::actions::move_line_down;
use crate::actions::move_line_up;

pub struct EditorNormal;

impl Mode for EditorNormal {
    const ID: &'static str = "simple_movement.editor.normal";
    type Widget = Editor;
    const TITLE: &'static str = "Editor Normal";
    const DESCRIPTION: &'static str = "Default editing mode with simple cursor movement.";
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
    ) -> Option<MovementOutcome> {
        // Cursor movement is handled via bound actions; this only processes text input.
        if let Some(intent) = self.mapper.map(input) {
            if let Some(txn) = intent.to_transaction(view.rope, view.selection) {
                return Some(MovementOutcome::Edit(txn));
            }
        }
        None
    }

    fn cursor_style(&self, _mode: &ModeId) -> keydo_core::tui::widget::cursor::CursorStyle {
        keydo_core::tui::widget::cursor::CursorStyle::Bar
    }
}

pub struct SimpleMovementPlugin;

impl Plugin for SimpleMovementPlugin {
    fn setup(
        &mut self,
        registrar: &mut keydo_core::plugin::PluginRegistrar<'_, Self>,
    ) -> keydo_core::plugin::PluginResult {
        registrar.widget_action::<MoveLineDown>().in_mode::<EditorNormal>().call(move_line_down)?;
        registrar.widget_action::<MoveLineUp>().in_mode::<EditorNormal>().call(move_line_up)?;
        registrar.widget_action::<MoveCharLeft>().in_mode::<EditorNormal>().call(move_char_left)?;
        registrar
            .widget_action::<MoveCharRight>()
            .in_mode::<EditorNormal>()
            .call(move_char_right)?;

        Ok(())
    }
}
