//! What each source says about a buffer's indentation, and how their answers combine.

use ropey::Rope;

use super::IndentStyle;
use super::IndentWidth;
use super::Indentation;
use super::TabWidth;
use super::auto_detect_indent_style;
use crate::editorconfig::EditorConfigProperties;

/// Whether levels are made of tabs or of spaces, apart from how wide.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum IndentKind {
    Tabs,
    Spaces,
}

/// What one source says about a buffer's indentation, each part on its own; `None` where it says
/// nothing. The width of a level of spaces says nothing about levels of tabs.
///
/// ```
/// use keydo_core::indent::IndentKind;
/// use keydo_core::indent::IndentSettings;
/// use keydo_core::indent::IndentWidth;
///
/// let mut indent = IndentSettings::default();
/// indent.kind = Some(IndentKind::Spaces);
/// indent.indent_width = IndentWidth::new(2);
/// ```
#[derive(Debug, Default, Copy, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct IndentSettings {
    pub kind: Option<IndentKind>,
    /// The columns a level of spaces takes.
    pub indent_width: Option<IndentWidth>,
    pub tab_width: Option<TabWidth>,
}

impl IndentSettings {
    /// `self`, with what it leaves unsaid taken from `below`.
    pub(crate) fn or(self, below: Self) -> Self {
        Self {
            kind: self.kind.or(below.kind),
            indent_width: self.indent_width.or(below.indent_width),
            tab_width: self.tab_width.or(below.tab_width),
        }
    }

    /// `self` over `base`, which says everything. Levels of spaces whose width no source gives
    /// take `base`'s, or its tab width when `base` indents with tabs.
    pub(crate) fn over(self, base: Indentation) -> Indentation {
        let tab_width = self.tab_width.unwrap_or(base.tab_width);
        let style = match self.kind.unwrap_or(base.style.kind()) {
            IndentKind::Tabs => IndentStyle::Tabs,
            IndentKind::Spaces => {
                IndentStyle::Spaces(self.indent_width.unwrap_or(match base.style {
                    IndentStyle::Spaces(width) => width,
                    IndentStyle::Tabs => tab_width.to_indent_width(),
                }))
            }
        };
        Indentation::new(style, tab_width)
    }
}

impl From<IndentStyle> for IndentSettings {
    fn from(style: IndentStyle) -> Self {
        let indent_width = match style {
            IndentStyle::Spaces(width) => Some(width),
            IndentStyle::Tabs => None,
        };
        Self { kind: Some(style.kind()), indent_width, tab_width: None }
    }
}

impl From<Option<IndentStyle>> for IndentSettings {
    fn from(style: Option<IndentStyle>) -> Self {
        style.map(Self::from).unwrap_or_default()
    }
}

/// What a buffer's file and its user say about its indentation. The language's and the editor's
/// are read when it is resolved, so a changed config or language needs nothing reset here.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct IndentSources {
    /// Set by the user for this buffer; outlives reloads.
    pub(crate) manual: Option<IndentStyle>,
    editorconfig: IndentSettings,
    /// `.editorconfig` makes a level of spaces as wide as the resolved tab width.
    editorconfig_size_is_tab_width: bool,
    /// What the text used when it was last opened or reloaded.
    detected: Option<IndentStyle>,
}

impl IndentSources {
    pub(crate) fn new(text: &Rope, editorconfig: &EditorConfigProperties) -> Self {
        let mut sources = Self::default();
        sources.detect(text, editorconfig);
        sources
    }

    /// Takes in what `.editorconfig` and `text` say now, keeping the manual style.
    pub(crate) fn detect(&mut self, text: &Rope, editorconfig: &EditorConfigProperties) {
        self.take_editorconfig(editorconfig);
        self.detected = auto_detect_indent_style(text);
    }

    /// Takes in what `.editorconfig` says now, for a file that moved, keeping the rest.
    pub(crate) fn take_editorconfig(&mut self, editorconfig: &EditorConfigProperties) {
        self.editorconfig = editorconfig.indent;
        self.editorconfig_size_is_tab_width = editorconfig.indent_size_is_tab_width;
    }

    /// Each part from the first source that gives it: manual, `.editorconfig`, detected,
    /// `language`, `editor`.
    pub(crate) fn resolve(&self, language: IndentSettings, editor: Indentation) -> Indentation {
        let manual = IndentSettings::from(self.manual);
        let resolved =
            manual.or(self.editorconfig).or(self.detected.into()).or(language).over(editor);
        match resolved.style() {
            IndentStyle::Spaces(_)
                if self.editorconfig_size_is_tab_width && manual.indent_width.is_none() =>
            {
                let width = resolved.tab_width().to_indent_width();
                Indentation::new(IndentStyle::Spaces(width), resolved.tab_width())
            }
            _ => resolved,
        }
    }
}

#[cfg(test)]
mod tests;
