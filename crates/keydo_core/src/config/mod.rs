use std::ffi::OsString;
use std::sync::Arc;
use std::time::Duration;

use crate::indent::IndentHeuristic;
use crate::indent::IndentWidth;
use crate::indent::Indentation;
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
    /// How buffers indent, part by part, where their manual style, `.editorconfig`, text and
    /// language say nothing.
    pub indentation: Indentation,
    /// How a new line's indentation is computed.
    pub indent_heuristic: IndentHeuristic,
    /// Enter and opening a line below or above a line comment start the new line with its token,
    /// and in a block quote with its markers.
    pub continue_comments: bool,
    /// Indent guides
    pub indent_guides: IndentGuidesConfig,
    /// Whether to tint the line the cursor is on, and the gutter beside it, in the colors the
    /// theme has for them.
    pub cursorline: bool,
    /// Whether to show the types and parameter names language servers put inside lines.
    pub inlay_hints: bool,
    /// What a save does to the text before writing it, where `.editorconfig` and the language
    /// say nothing.
    pub format: FormatConfig,
}

impl Default for EditorConfig {
    fn default() -> Self {
        Self {
            scrolloff: 3,
            text_width: 80,
            soft_wrap: SoftWrapConfig::default(),
            whitespace: WhitespaceConfig::default(),
            indentation: Indentation::spaces(IndentWidth::new(4).expect("4 is 1 to 16")),
            indent_heuristic: IndentHeuristic::default(),
            continue_comments: true,
            indent_guides: IndentGuidesConfig::default(),
            cursorline: true,
            inlay_hints: true,
            format: FormatConfig::default(),
        }
    }
}

/// Whether a save runs the language's formatter, how long a format waits, and the cleanups a save
/// makes.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct FormatConfig {
    /// Remove the spaces and tabs that end each line.
    pub trim_trailing_whitespace: bool,
    /// End text that does not end with a line break with the buffer's line ending.
    pub insert_final_newline: bool,
    /// Run the language's formatter before writing. Off by default.
    pub on_save: bool,
    /// How long a format waits for its formatter. 2 s by default.
    pub timeout: Duration,
}

impl Default for FormatConfig {
    fn default() -> Self {
        Self {
            trim_trailing_whitespace: false,
            insert_final_newline: false,
            on_save: false,
            timeout: Duration::from_secs(2),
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
    /// The theme to start in when the editor has none called `name`. Without one, building the
    /// editor fails. The builder clears it once it has settled on a theme.
    pub fallback: Option<String>,
}

impl ThemeConfig {
    pub fn new(name: impl Into<String>) -> Self {
        Self { name: name.into(), fallback: None }
    }

    /// The theme `KEYDO_THEME` names, or the default when it is unset or empty.
    ///
    /// The server reads its own environment, once, as it starts. A name the editor has no theme by
    /// is logged as a warning and the default used, so a typo cannot stop the editor from starting.
    pub fn from_env() -> Self {
        Self::from_var(std::env::var_os("KEYDO_THEME"))
    }

    fn from_var(value: Option<OsString>) -> Self {
        let default = Self::default();
        match value {
            Some(name) if !name.is_empty() => {
                Self { name: name.to_string_lossy().into_owned(), fallback: Some(default.name) }
            }
            _ => default,
        }
    }
}

impl Default for ThemeConfig {
    fn default() -> Self {
        Self::new(crate::theme::NOCTIS_BORDO)
    }
}

#[cfg(test)]
mod tests;
