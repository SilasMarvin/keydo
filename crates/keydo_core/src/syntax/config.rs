use regex_cursor::engines::meta;
use serde::Deserialize;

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
pub struct Configuration {
    #[serde(default)]
    pub language: Vec<LanguageConfiguration>,
}

#[derive(Clone, Debug, Deserialize)]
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
    pub injection_regex: Option<meta::Regex>,

    #[serde(default)]
    pub editor: EditorConfigOverride,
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
        // Plugins add their own keys here (`language-servers`, `[language-server.*]`); serde
        // must keep ignoring them.
        let config: Configuration = keydo_loader::config::default_lang_config()
            .try_into()
            .expect("runtime/languages.toml matches Configuration");
        assert!(
            config.language.iter().any(|language| language.name == "rust"),
            "rust should be among the built-in languages"
        );
    }

    /// A user's languages.toml reaches this conversion, so it has to fail rather than panic.
    #[test]
    fn a_language_missing_a_required_key_is_an_error() {
        let value: toml::Value =
            toml::from_str("[[language]]\nname = \"zig\"\n").expect("valid toml");
        let config: Result<Configuration, _> = value.try_into();
        assert!(config.is_err(), "a language with no scope should not deserialize");
    }
}
