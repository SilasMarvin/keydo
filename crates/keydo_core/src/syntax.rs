/// Indicates which highlight should be applied to a region of source code.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct Highlight(pub usize);

/// Represents a single step in rendering a syntax-highlighted document.
#[derive(Copy, Clone, Debug)]
pub enum HighlightEvent {
    Source { start: usize, end: usize },
    HighlightStart(Highlight),
    HighlightEnd,
}

/// Optional overrides for language-specific editor behavior.
///
/// Fields mirror [`crate::settings::EditorSettings`]; use `None` to inherit the global value.
#[derive(Debug, Clone, Default)]
pub struct EditorSettingsOverride {
    /// Override `EditorSettings::indent_with_tabs`.
    pub indent_with_tabs: Option<bool>,
    /// Override `EditorSettings::tab_width`.
    pub tab_width: Option<u16>,
    /// Override `EditorSettings::text_width`.
    pub text_width: Option<u16>,
    /// Override `EditorSettings::soft_wrap`.
    pub soft_wrap: Option<SoftWrapSettingsOverride>,
}

/// Optional overrides for [`crate::settings::SoftWrapSettings`].
#[derive(Debug, Clone, Default)]
pub struct SoftWrapSettingsOverride {
    /// Override `SoftWrapSettings::enable`.
    pub enable: Option<bool>,
    /// Override `SoftWrapSettings::max_wrap`.
    pub max_wrap: Option<u16>,
    /// Override `SoftWrapSettings::max_indent_retain`.
    pub max_indent_retain: Option<u16>,
    /// Override `SoftWrapSettings::wrap_indicator`.
    pub wrap_indicator: Option<String>,
    /// Override `SoftWrapSettings::wrap_at_text_width`.
    pub wrap_at_text_width: Option<bool>,
}

#[derive(Clone, Debug, Default)]
pub struct LanguageSettings {
    /// Per-language overrides for [`crate::settings::EditorSettings`].
    pub editor: EditorSettingsOverride,
}
