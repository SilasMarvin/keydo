use crossterm::event::KeyCode;
use keydo_core::graphemes;
use keydo_core::mode::Mode;
use keydo_core::mode::ModeId;
use keydo_core::plugin::Plugin;
use keydo_core::selection::Selection;
use keydo_core::term::TerminalInput;
use keydo_core::tui::widget::editor::Editor;
use keydo_core::tui::widget::editor::movement::EditorMovement;
use keydo_core::tui::widget::editor::movement::EditorMovementFactory;
use keydo_core::tui::widget::editor::movement::EditorView;
use keydo_core::tui::widget::editor::movement::MovementOutcome;
use keydo_core::tui::widget::editor::utils::move_vert;

pub mod actions;

use crate::actions::MoveLineDown;
use crate::actions::move_line_down;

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
        Box::new(SimpleMovement)
    }

    fn default_mode(&self) -> ModeId {
        EditorNormal::ID.into()
    }
}

pub struct SimpleMovement;

impl EditorMovement for SimpleMovement {
    fn handle_input(
        &mut self,
        input: &TerminalInput,
        view: EditorView<'_>,
    ) -> Option<MovementOutcome> {
        let TerminalInput::Key(key) = input else {
            return None;
        };

        let cursor = view.selection.primary().cursor(view.doc);
        let new_selection = match key.code {
            KeyCode::Left => Selection::point(graphemes::prev_grapheme_boundary(view.doc, cursor)),
            KeyCode::Right => Selection::point(graphemes::next_grapheme_boundary(view.doc, cursor)),
            KeyCode::Up => move_vert(view.doc, view.selection.clone(), -1, false),
            KeyCode::Down => move_vert(view.doc, view.selection.clone(), 1, false),
            _ => return None,
        };

        Some(MovementOutcome::Move(new_selection))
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

        Ok(())
    }
}
