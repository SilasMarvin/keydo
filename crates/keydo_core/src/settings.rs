use std::sync::Arc;

use crate::tui::widget::editor::NoopEditorMovementFactory;
use crate::tui::widget::editor::movement::EditorMovementFactory;

pub struct EditorSettings {
    pub tab_size: u16,
    pub scrolloff: u16,
}

impl Default for EditorSettings {
    fn default() -> Self {
        Self { tab_size: 4, scrolloff: 3 }
    }
}

pub struct GlobalSettings {
    pub editor_movement: Arc<dyn EditorMovementFactory>,
    pub editor: EditorSettings,
}

impl Default for GlobalSettings {
    fn default() -> Self {
        Self {
            editor_movement: Arc::new(NoopEditorMovementFactory),
            editor: EditorSettings::default(),
        }
    }
}
