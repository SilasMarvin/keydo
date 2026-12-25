//! This editor's own movement. It types text and nothing else yet.
//!
//! Write motions as actions and bind them in [`Editing`]. `keydo_simple_movement` is a small,
//! complete example.

use keydo_core::context::Ctx;
use keydo_core::context::InWindow;
use keydo_core::input::TextInputMapper;
use keydo_core::mode::Mode;
use keydo_core::mode::ModeId;
use keydo_core::register_mode;
use keydo_core::term::TerminalInput;
use keydo_core::tui::widget::cursor::CursorStyle;
use keydo_core::tui::widget::editor::Editor;
use keydo_core::tui::widget::editor::movement::EditorMovement;
use keydo_core::tui::widget::editor::movement::EditorMovementFactory;
use keydo_core::tui::widget::editor::movement::EditorView;
use keydo_core::tui::widget::editor::movement::MovementOutcome;

/// The mode the editor is in. Add more for modal editing.
pub struct Editing;

impl Mode for Editing {
    const ID: &'static str = "user.editing";
    const TITLE: &'static str = "Edit";
    const DESCRIPTION: &'static str = "Type text.";
    type Widget = Editor;
}

register_mode!(Editing);

pub struct MovementFactory;

impl EditorMovementFactory for MovementFactory {
    fn create(&self) -> Box<dyn EditorMovement> {
        Box::new(Movement::default())
    }

    fn default_mode(&self) -> ModeId {
        ModeId::of::<Editing>()
    }
}

#[derive(Default)]
struct Movement {
    mapper: TextInputMapper,
}

impl EditorMovement for Movement {
    /// Gets the input no key binding took.
    fn handle_input(
        &mut self,
        input: &TerminalInput,
        view: EditorView<'_>,
        _mode: ModeId,
        _ctx: Ctx<'_, InWindow>,
    ) -> Option<MovementOutcome> {
        let intent = self.mapper.map(input)?;
        Some(MovementOutcome::Edit(view.replacing_selection().edit(&intent)?))
    }

    fn cursor_style(&self, _mode: &ModeId) -> CursorStyle {
        CursorStyle::Bar
    }

    fn cursor_between_chars(&self) -> bool {
        true
    }
}
