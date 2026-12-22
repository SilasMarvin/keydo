use regex_cursor::engines::meta;
use serde::Deserialize;

use crate::indent::IndentLayer;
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

    /// How the language indents, part by part, where the file's `.editorconfig` and text say
    /// nothing: `indent = { style = "spaces", width = 2, tab_width = 2 }`, every key optional.
    #[serde(default)]
    pub(crate) indent: IndentLayer,

    /// Tokens that start a line comment.
    #[serde(default)]
    pub comment_tokens: Vec<String>,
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
    use crate::indent::IndentWidth;
    use crate::indent::Indentation;
    use crate::indent::TabWidth;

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
        let editor = Indentation::tabs(TabWidth::new(8).expect("1 to 16"));
        let indent = |name: &str| {
            let language = config.language.iter().find(|language| language.name == name);
            language.map(|language| language.indent.over(editor))
        };
        // The tab width is left to the editor.
        let spaces = |width| {
            let spaces = Indentation::spaces(IndentWidth::new(width).expect("1 to 16"));
            Some(spaces.with_tab_width(editor.tab_width()))
        };
        assert_eq!(indent("rust"), spaces(4));
        assert_eq!(indent("python"), spaces(4));
        assert_eq!(indent("markdown"), spaces(2));
        assert_eq!(indent("lean"), spaces(2));
    }

    #[test]
    fn an_indent_with_an_unknown_key_is_an_error() {
        let value: toml::Value = toml::from_str(
            "[[language]]\nname = \"x\"\nscope = \"source.x\"\n\
             indent = { tab_width = 4, unit = \"    \" }\n",
        )
        .expect("valid toml");
        let config: Result<Configuration, _> = value.try_into();
        assert!(config.is_err(), "`unit` is not how keydo spells an indent");
    }

    #[test]
    fn a_language_missing_a_required_key_is_an_error() {
        let value: toml::Value =
            toml::from_str("[[language]]\nname = \"zig\"\n").expect("valid toml");
        let config: Result<Configuration, _> = value.try_into();
        assert!(config.is_err(), "a language with no scope should not deserialize");
    }
}
