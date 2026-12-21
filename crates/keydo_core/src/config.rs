use std::num::NonZeroU16;
use std::sync::Arc;

use crate::indent::IndentHeuristic;
use crate::indent::IndentStyle;
use crate::keymap::KeySequence;
use crate::keymap::default_leader_sequence;
use crate::multiplexer::Multiplexer;
use crate::tui::widget::editor::movement::EditorMovementFactory;
use crate::whitespace::WhitespaceCharacters;
use crate::whitespace::WhitespaceRender;

#[derive(Clone, Default)]
#[non_exhaustive]
pub struct WhitespaceConfig {
    pub render: WhitespaceRender,
    pub characters: WhitespaceCharacters,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct IndentGuidesConfig {
    pub render: bool,
    pub character: char,
    pub skip_levels: u8,
}

impl Default for IndentGuidesConfig {
    fn default() -> Self {
        Self { skip_levels: 0, render: false, character: '│' }
    }
}

#[derive(Clone)]
#[non_exhaustive]
pub struct EditorConfig {
    /// Minimum number of lines kept visible above and below the cursor.
    pub scrolloff: u16,
    /// Preferred line width for wrapping and formatting.
    pub text_width: u16,
    /// Soft-wrap configuration for rendering.
    pub soft_wrap: SoftWrapConfig,
    /// White-space config for rendering.
    pub whitespace: WhitespaceConfig,
    /// Indent style for buffers whose file, `.editorconfig` and language say nothing.
    pub indent_style: IndentStyle,
    /// Columns a tab advances to the next multiple of, unless the buffer's `.editorconfig` or
    /// language says otherwise.
    pub tab_width: NonZeroU16,
    /// How a new line's indentation is computed.
    pub indent_heuristic: IndentHeuristic,
    /// Enter and opening a line below or above a line comment start the new line with its token.
    pub continue_comments: bool,
    /// Tab after text on the line moves past the syntax node the cursor is in, rather than
    /// indenting.
    pub smart_tab: bool,
    /// Indent guides
    pub indent_guides: IndentGuidesConfig,
}

impl Default for EditorConfig {
    fn default() -> Self {
        Self {
            scrolloff: 3,
            text_width: 80,
            soft_wrap: SoftWrapConfig::default(),
            whitespace: WhitespaceConfig::default(),
            indent_style: IndentStyle::Spaces(4),
            tab_width: NonZeroU16::new(4).expect("4 is not zero"),
            indent_heuristic: IndentHeuristic::default(),
            continue_comments: true,
            smart_tab: true,
            indent_guides: IndentGuidesConfig::default(),
        }
    }
}

#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct SoftWrapConfig {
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

impl Default for SoftWrapConfig {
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

#[derive(Clone)]
#[non_exhaustive]
pub struct GlobalConfig {
    pub editor_movement: Arc<dyn EditorMovementFactory>,
    pub editor: EditorConfig,
    pub leader: KeySequence,
    pub multiplexer: Arc<dyn Multiplexer>,
    pub theme: ThemeConfig,
}

impl GlobalConfig {
    /// `editor_movement` and `multiplexer`, with every other setting at its default.
    pub fn new(
        editor_movement: Arc<dyn EditorMovementFactory>,
        multiplexer: Arc<dyn Multiplexer>,
    ) -> Self {
        Self {
            editor_movement,
            editor: EditorConfig::default(),
            leader: default_leader_sequence(),
            multiplexer,
            theme: ThemeConfig::default(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct ThemeConfig {
    pub name: String,
}

impl ThemeConfig {
    pub fn new(name: impl Into<String>) -> Self {
        Self { name: name.into() }
    }
}

impl Default for ThemeConfig {
    fn default() -> Self {
        Self { name: crate::theme::NOCTIS_BORDO.to_string() }
    }
}
