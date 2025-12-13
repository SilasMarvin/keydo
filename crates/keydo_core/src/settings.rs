use std::sync::Arc;

use crate::tui::widget::editor::NoopEditorMovementFactory;
use crate::tui::widget::editor::movement::EditorMovementFactory;

pub struct GlobalSettings {
    pub editor_movement: Arc<dyn EditorMovementFactory>,
    pub tab_size: u16,
}

impl Default for GlobalSettings {
    fn default() -> Self {
        Self { editor_movement: Arc::new(NoopEditorMovementFactory), tab_size: 4 }
    }
}
