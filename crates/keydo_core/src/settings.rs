use std::sync::Arc;

use crate::keymap::KeySequence;
use crate::keymap::default_leader_sequence;
use crate::tui::widget::editor::NoopEditorMovementFactory;
use crate::tui::widget::editor::movement::EditorMovementFactory;

pub struct EditorSettings {
    /// Whether Tab inserts a literal tab character; when false, inserts spaces.
    pub indent_with_tabs: bool,
    /// Display width of a tab, and the number of spaces inserted when indent_with_tabs is false.
    pub tab_width: u16,
    /// Minimum number of lines kept visible above and below the cursor.
    pub scrolloff: u16,
}

impl Default for EditorSettings {
    fn default() -> Self {
        Self { indent_with_tabs: true, tab_width: 8, scrolloff: 3 }
    }
}

pub struct GlobalSettings {
    pub editor_movement: Arc<dyn EditorMovementFactory>,
    pub editor: EditorSettings,
    pub leader: KeySequence,
}

impl Default for GlobalSettings {
    fn default() -> Self {
        Self {
            editor_movement: Arc::new(NoopEditorMovementFactory),
            editor: EditorSettings::default(),
            leader: default_leader_sequence(),
        }
    }
}
