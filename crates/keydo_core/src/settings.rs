use std::path::PathBuf;
use std::sync::Arc;

use crate::keymap::KeySequence;
use crate::multiplexer::MultiplexerConfig;
use crate::paths;
use crate::tui::widget::editor::movement::EditorMovementFactory;

pub struct EditorSettings {
    /// Whether Tab inserts a literal tab character; when false, inserts spaces.
    pub indent_with_tabs: bool,
    /// Display width of a tab, and the number of spaces inserted when indent_with_tabs is false.
    pub tab_width: u16,
    /// Minimum number of lines kept visible above and below the cursor.
    pub scrolloff: u16,
    /// Preferred line width for wrapping and formatting.
    pub text_width: u16,
    /// Soft-wrap configuration for rendering.
    pub soft_wrap: SoftWrapSettings,
}

impl Default for EditorSettings {
    fn default() -> Self {
        Self {
            indent_with_tabs: true,
            tab_width: 8,
            scrolloff: 3,
            text_width: 80,
            soft_wrap: SoftWrapSettings::default(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct SoftWrapSettings {
    /// Whether to soft-wrap lines that exceed the viewport width.
    pub enable: bool,
    /// Maximum space left free at the end of the line before splitting words.
    pub max_wrap: u16,
    /// Maximum indentation carried over to soft-wrapped lines.
    pub max_indent_retain: u16,
    /// Indicator placed at the start of soft-wrapped lines.
    pub wrap_indicator: String,
    /// Soft-wrap at `text_width` instead of viewport width if it is shorter.
    pub wrap_at_text_width: bool,
}

impl Default for SoftWrapSettings {
    fn default() -> Self {
        Self {
            enable: false,
            max_wrap: 20,
            max_indent_retain: 40,
            wrap_indicator: "-> ".to_string(),
            wrap_at_text_width: false,
        }
    }
}

pub struct GlobalSettings {
    pub editor_movement: Arc<dyn EditorMovementFactory>,
    pub editor: EditorSettings,
    pub leader: KeySequence,
    pub multiplexer: MultiplexerConfig,
    pub theme: ThemeSettings,
}

#[derive(Debug, Clone)]
pub struct ThemeSettings {
    pub name: String,
    pub search_dirs: Vec<PathBuf>,
}

impl ThemeSettings {
    pub fn new(name: impl Into<String>, search_dirs: Vec<PathBuf>) -> Self {
        Self { name: name.into(), search_dirs }
    }
}

impl Default for ThemeSettings {
    fn default() -> Self {
        Self { name: "default".to_string(), search_dirs: paths::default_theme_dirs() }
    }
}
