//! Server definitions, read from the same `languages.toml` the rest of the editor uses.
//!
//! `keydo_core` has no language-server type and does not need one. The loader already merges
//! the user's file over the built-in defaults as raw TOML, and serde drops keys it does not
//! know about, so this plugin owns its own schema and its own error messages:
//!
//! ```toml
//! [[language]]
//! name = "rust"
//! language-servers = ["rust-analyzer"]
//!
//! [language-server.rust-analyzer]
//! command = "rust-analyzer"
//! ```
//!
//! One server serves several languages, which is why the definitions are a separate table
//! rather than nested under each language.

use std::collections::HashMap;

use serde::Deserialize;
use snafu::Snafu;

#[derive(Debug, Snafu)]
pub enum ConfigError {
    #[snafu(display("Reading languages.toml: {source}"))]
    Load { source: keydo_loader::config::ConfigError },
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
pub struct ServerConfig {
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
}

#[derive(Debug, Default)]
pub struct Config {
    definitions: HashMap<String, ServerConfig>,
    by_language: HashMap<String, Vec<String>>,
}

impl Config {
    pub fn load() -> Result<Self, ConfigError> {
        let merged = keydo_loader::config::user_lang_config()
            .map_err(|source| ConfigError::Load { source })?;
        Ok(Self::from_toml(&merged))
    }

    /// Languages with no `language-servers` key contribute nothing, which is how a language
    /// opts out: by saying nothing.
    pub fn from_toml(merged: &toml::Value) -> Self {
        let mut definitions = HashMap::new();
        if let Some(table) = merged.get("language-server").and_then(toml::Value::as_table) {
            for (name, value) in table {
                match value.clone().try_into::<ServerConfig>() {
                    Ok(config) => {
                        definitions.insert(name.clone(), config);
                    }
                    Err(source) => {
                        tracing::error!(
                            "[language-server.{name}] is not a server definition: {source}"
                        );
                    }
                }
            }
        }

        let mut by_language = HashMap::new();
        if let Some(languages) = merged.get("language").and_then(toml::Value::as_array) {
            for entry in languages {
                let Some(name) = entry.get("name").and_then(toml::Value::as_str) else {
                    continue;
                };
                let servers: Vec<String> = entry
                    .get("language-servers")
                    .and_then(toml::Value::as_array)
                    .map(|names| {
                        names.iter().filter_map(toml::Value::as_str).map(str::to_string).collect()
                    })
                    .unwrap_or_default();
                if !servers.is_empty() {
                    by_language.insert(name.to_string(), servers);
                }
            }
        }

        Self { definitions, by_language }
    }

    /// Servers configured for `language`, in the order the language named them. A name with
    /// no matching definition is skipped with a warning rather than failing the language.
    pub fn servers_for(&self, language: &str) -> Vec<(&str, &ServerConfig)> {
        let Some(names) = self.by_language.get(language) else {
            return Vec::new();
        };
        names
            .iter()
            .filter_map(|name| match self.definitions.get(name) {
                Some(config) => Some((name.as_str(), config)),
                None => {
                    tracing::warn!(
                        "language {language} names server {name}, which has no \
                         [language-server.{name}] definition"
                    );
                    None
                }
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(text: &str) -> Config {
        Config::from_toml(&toml::from_str(text).expect("valid toml"))
    }

    #[test]
    fn reads_a_server_and_its_languages() {
        let config = parse(
            r#"
            [[language]]
            name = "rust"
            language-servers = ["rust-analyzer"]

            [language-server.rust-analyzer]
            command = "rust-analyzer"
            args = ["--log-file", "/tmp/ra.log"]
            "#,
        );
        let servers = config.servers_for("rust");
        assert_eq!(servers.len(), 1);
        assert_eq!(servers[0].0, "rust-analyzer");
        assert_eq!(servers[0].1.command, "rust-analyzer");
        assert_eq!(servers[0].1.args, ["--log-file", "/tmp/ra.log"]);
    }

    #[test]
    fn one_server_can_back_several_languages() {
        let config = parse(
            r#"
            [[language]]
            name = "typescript"
            language-servers = ["ts-ls"]

            [[language]]
            name = "javascript"
            language-servers = ["ts-ls"]

            [language-server.ts-ls]
            command = "typescript-language-server"
            "#,
        );
        assert_eq!(config.servers_for("typescript"), config.servers_for("javascript"));
    }

    #[test]
    fn a_language_without_servers_gets_none() {
        let config = parse(
            r#"
            [[language]]
            name = "markdown"
            "#,
        );
        assert!(config.servers_for("markdown").is_empty());
        assert!(config.servers_for("nothing-configured").is_empty());
    }

    #[test]
    fn a_dangling_server_name_is_skipped_not_fatal() {
        let config = parse(
            r#"
            [[language]]
            name = "rust"
            language-servers = ["missing", "rust-analyzer"]

            [language-server.rust-analyzer]
            command = "rust-analyzer"
            "#,
        );
        let servers = config.servers_for("rust");
        assert_eq!(servers.len(), 1, "the configured one still starts");
        assert_eq!(servers[0].0, "rust-analyzer");
    }

    #[test]
    fn the_built_in_languages_file_parses() {
        // It configures no servers yet; what matters is that reading it is not an error.
        let config = Config::from_toml(&keydo_loader::config::default_lang_config());
        assert!(config.servers_for("rust").is_empty());
    }
}
