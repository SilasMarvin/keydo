use std::num::NonZeroU16;

use regex_cursor::engines::meta;
use serde::Deserialize;

use crate::indent::IndentStyle;
use crate::syntax::EditorConfigOverride;

fn deserialize_regex<'de, D>(deserializer: D) -> Result<Option<meta::Regex>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Option::<String>::deserialize(deserializer)?
        .map(|buf| meta::Regex::new(&buf).map_err(serde::de::Error::custom))
        .transpose()
}

#[derive(Debug, Deserialize)]
#[non_exhaustive]
pub struct Configuration {
    #[serde(default)]
    pub language: Vec<LanguageConfiguration>,
}

#[derive(Clone, Debug, Deserialize)]
#[non_exhaustive]
pub struct LanguageConfiguration {
    pub name: String,
    #[serde(default)]
    pub grammar: Option<String>,
    pub scope: String,
    #[serde(default)]
    pub file_types: Vec<FileType>,
    #[serde(default)]
    pub shebangs: Vec<String>,

    #[serde(default, skip_serializing, deserialize_with = "deserialize_regex")]
    pub(crate) injection_regex: Option<meta::Regex>,

    #[serde(default)]
    pub editor: EditorConfigOverride,

    /// How the language indents when the file's `.editorconfig` and text say nothing.
    #[serde(default)]
    pub indent: Option<LanguageIndent>,

    /// Tokens that start a line comment.
    #[serde(default)]
    pub comment_tokens: Vec<String>,

    /// Delimiters of a block comment.
    #[serde(default)]
    pub block_comment_tokens: Vec<BlockCommentToken>,
}

/// A language's `indent = { tab_width = 4, unit = "    " }`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[non_exhaustive]
pub struct LanguageIndent {
    pub tab_width: NonZeroU16,
    /// One level: a tab, or 1 to 16 spaces.
    pub unit: IndentStyle,
}

/// A block comment's `{ start = "/*", end = "*/" }`.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[non_exhaustive]
pub struct BlockCommentToken {
    pub start: String,
    pub end: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(untagged)]
pub enum FileType {
    Extension(String),
    Glob { glob: String },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_built_in_languages_file_deserializes() {
        // Plugins add their own keys here; serde must keep ignoring them.
        let config: Configuration = keydo_loader::config::default_lang_config()
            .try_into()
            .expect("runtime/languages.toml matches Configuration");
        assert!(
            config.language.iter().any(|language| language.name == "rust"),
            "rust should be among the built-in languages"
        );
    }

    #[test]
    fn the_built_in_languages_say_how_they_indent() {
        let config: Configuration =
            keydo_loader::config::default_lang_config().try_into().expect("valid");
        let indent = |name: &str| {
            let language = config.language.iter().find(|language| language.name == name);
            language.and_then(|language| language.indent).map(|indent| indent.unit)
        };
        assert_eq!(indent("rust"), Some(IndentStyle::Spaces(4)));
        assert_eq!(indent("python"), Some(IndentStyle::Spaces(4)));
        assert_eq!(indent("markdown"), Some(IndentStyle::Spaces(2)));
        assert_eq!(indent("lean"), Some(IndentStyle::Spaces(2)));
    }

    #[test]
    fn an_indent_unit_that_is_not_one_level_is_an_error() {
        let value: toml::Value = toml::from_str(
            "[[language]]\nname = \"x\"\nscope = \"source.x\"\n\
             indent = { tab_width = 4, unit = \"\\t \" }\n",
        )
        .expect("valid toml");
        let config: Result<Configuration, _> = value.try_into();
        assert!(config.is_err(), "a tab then a space is not an indent unit");
    }

    #[test]
    fn a_language_missing_a_required_key_is_an_error() {
        let value: toml::Value =
            toml::from_str("[[language]]\nname = \"zig\"\n").expect("valid toml");
        let config: Result<Configuration, _> = value.try_into();
        assert!(config.is_err(), "a language with no scope should not deserialize");
    }
}
