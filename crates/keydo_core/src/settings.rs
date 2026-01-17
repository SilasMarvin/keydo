use std::path::PathBuf;
use std::sync::Arc;

use keydo_loader::config;

use crate::indent::IndentStyle;
use crate::keymap::KeySequence;
use crate::multiplexer::MultiplexerConfig;
use crate::tui::widget::editor::movement::EditorMovementFactory;
use crate::whitespace::WhitespaceCharacters;
use crate::whitespace::WhitespaceRender;

#[derive(Default)]
pub struct WhitespaceSettings {
    pub render: WhitespaceRender,
    pub characters: WhitespaceCharacters,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndentGuidesSettings {
    pub render: bool,
    pub character: char,
    pub skip_levels: u8,
}

impl Default for IndentGuidesSettings {
    fn default() -> Self {
        Self { skip_levels: 0, render: false, character: '│' }
    }
}

pub struct EditorSettings {
    /// Minimum number of lines kept visible above and below the cursor.
    pub scrolloff: u16,
    /// Preferred line width for wrapping and formatting.
    pub text_width: u16,
    /// Soft-wrap configuration for rendering.
    pub soft_wrap: SoftWrapSettings,
    /// White-space settings for rendering.
    pub whitespace: WhitespaceSettings,
    /// Indent style
    pub indent_style: IndentStyle,
    /// Indent width
    pub indent_width: u16,
    /// Indent guides
    pub indent_guides: IndentGuidesSettings,
}

impl Default for EditorSettings {
    fn default() -> Self {
        Self {
            scrolloff: 3,
            text_width: 80,
            soft_wrap: SoftWrapSettings::default(),
            whitespace: WhitespaceSettings::default(),
            indent_style: IndentStyle::Tabs,
            indent_width: 4,
            indent_guides: IndentGuidesSettings::default(),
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
        Self { name: "default".to_string(), search_dirs: config::default_theme_dirs() }
    }
}
