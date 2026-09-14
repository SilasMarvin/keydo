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
//! roots = ["Cargo.toml"]
//! ```
//!
//! One server serves several languages, which is why the definitions are a separate table
//! rather than nested under each language.

use std::collections::HashMap;
use std::path::Path;
use std::path::PathBuf;

use serde::Deserialize;
use snafu::Snafu;

#[derive(Debug, Snafu)]
pub enum ConfigError {
    #[snafu(display("Reading languages.toml: {source}"))]
    Load { source: keydo_loader::config::ConfigError },
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
pub struct ServerConfig {
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    /// Settings for the server itself, handed over at startup as `initializationOptions`.
    ///
    /// `args` is the command line; this is what the server is told once it is running. Every
    /// server spells its own settings its own way and the protocol carries them as one opaque
    /// blob, so whatever TOML the user wrote is converted to JSON and passed through unread.
    #[serde(default)]
    pub config: Option<toml::Value>,
    /// Files that mark a project root, searched upward from the file being opened, **in the
    /// order given**: every ancestor is tried against the first marker before the second is
    /// considered at all.
    ///
    /// The editor's own root is wherever a file happened to be opened from, which is not
    /// where a server wants to be pointed — rust-analyzer given `src/` finds no `Cargo.toml`
    /// above it and analyzes nothing. The ordering is what separates a workspace from its
    /// members: `Cargo.lock` sits only at the workspace root, so listing it first means every
    /// crate in a workspace shares one server instead of starting one apiece.
    #[serde(default)]
    pub roots: Vec<String>,
}

impl ServerConfig {
    /// This server's `initializationOptions`: its `config` table as JSON.
    pub fn initialization_options(&self) -> Option<serde_json::Value> {
        self.config.as_ref().map(to_json)
    }

    /// The root to start this server in for `file`: the nearest ancestor holding the
    /// earliest-listed marker that matches anywhere, or `fallback` when none does.
    pub fn root_for(&self, file: &Path, fallback: &Path) -> PathBuf {
        for marker in &self.roots {
            let mut dir = file.parent();
            while let Some(candidate) = dir {
                if candidate.join(marker).exists() {
                    return candidate.to_path_buf();
                }
                dir = candidate.parent();
            }
        }
        fallback.to_path_buf()
    }
}

/// TOML as JSON. Server settings are written in the config file and carried on the wire, and
/// every TOML type but one has an exact JSON counterpart.
fn to_json(value: &toml::Value) -> serde_json::Value {
    match value {
        toml::Value::String(text) => serde_json::Value::String(text.clone()),
        toml::Value::Integer(number) => serde_json::Value::from(*number),
        // JSON has no non-finite numbers, and TOML's `nan` and `inf` are what would arrive
        // here. No server setting is either, so null — "nothing" — is the honest reading.
        toml::Value::Float(number) => serde_json::Number::from_f64(*number)
            .map_or(serde_json::Value::Null, serde_json::Value::Number),
        toml::Value::Boolean(flag) => serde_json::Value::Bool(*flag),
        // The one with no counterpart. Written out the way TOML spells it, which is RFC 3339
        // — the same thing a server reading a date out of JSON expects.
        toml::Value::Datetime(when) => serde_json::Value::String(when.to_string()),
        toml::Value::Array(items) => items.iter().map(to_json).collect(),
        toml::Value::Table(table) => serde_json::Value::Object(
            table.iter().map(|(key, value)| (key.clone(), to_json(value))).collect(),
        ),
    }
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
    fn a_servers_settings_are_read_and_handed_over_as_json() {
        let config = parse(
            r#"
            [[language]]
            name = "rust"
            language-servers = ["rust-analyzer"]

            [language-server.rust-analyzer]
            command = "rust-analyzer"

            [language-server.rust-analyzer.config]
            diagnostics.experimental.enable = true
            check.command = "clippy"
            "#,
        );

        let options = config.servers_for("rust")[0].1.initialization_options().expect("settings");

        assert_eq!(options["diagnostics"]["experimental"]["enable"], serde_json::json!(true));
        assert_eq!(options["check"]["command"], serde_json::json!("clippy"));
    }

    /// A server told nothing is told nothing, rather than told an empty object: some read the
    /// key only when it is there.
    /// The default the editor ships turned on. rust-analyzer reports nothing but syntax errors
    /// without it, so this is the difference between a mistyped import showing up as it is
    /// typed and not showing up until `cargo check` runs on the next save.
    #[test]
    fn rust_analyzer_ships_with_name_resolution_turned_on() {
        let config = Config::from_toml(&keydo_loader::config::default_lang_config());

        let options = config.servers_for("rust")[0].1.initialization_options().expect("settings");

        assert_eq!(options["diagnostics"]["experimental"]["enable"], serde_json::json!(true));
    }

    #[test]
    fn a_server_with_no_settings_has_no_options() {
        let config = parse(
            r#"
            [[language]]
            name = "rust"
            language-servers = ["rust-analyzer"]

            [language-server.rust-analyzer]
            command = "rust-analyzer"
            "#,
        );

        assert!(config.servers_for("rust")[0].1.initialization_options().is_none());
    }

    #[test]
    fn every_toml_type_crosses_to_the_json_that_means_the_same() {
        let value: toml::Value = toml::from_str(
            r#"
            text = "a"
            number = 3
            fraction = 1.5
            flag = false
            list = [1, "two"]
            nested = { deep = true }
            when = 1979-05-27T07:32:00Z
            "#,
        )
        .expect("valid toml");

        let json = to_json(&value);

        assert_eq!(json["text"], serde_json::json!("a"));
        assert_eq!(json["number"], serde_json::json!(3));
        assert_eq!(json["fraction"], serde_json::json!(1.5));
        assert_eq!(json["flag"], serde_json::json!(false));
        assert_eq!(json["list"], serde_json::json!([1, "two"]));
        assert_eq!(json["nested"]["deep"], serde_json::json!(true));
        assert_eq!(json["when"], serde_json::json!("1979-05-27T07:32:00Z"));
    }

    /// A definition the plugin cannot read is skipped, and settings it cannot read must not
    /// take the definition down with them: they are opaque, so there is nothing to reject.
    #[test]
    fn settings_of_any_shape_are_accepted() {
        let config = parse(
            r#"
            [[language]]
            name = "rust"
            language-servers = ["rust-analyzer"]

            [language-server.rust-analyzer]
            command = "rust-analyzer"

            [language-server.rust-analyzer.config]
            somethingWeHaveNeverHeardOf = [{ a = 1 }]
            "#,
        );

        assert_eq!(config.servers_for("rust").len(), 1);
    }

    #[test]
    fn the_root_is_the_nearest_ancestor_holding_a_marker() {
        let dir = tempfile::tempdir().expect("temp dir");
        let project = dir.path().join("project");
        let deep = project.join("src").join("nested");
        std::fs::create_dir_all(&deep).expect("dirs");
        std::fs::write(project.join("Cargo.toml"), "[package]").expect("marker");

        let config = ServerConfig {
            command: "rust-analyzer".into(),
            args: Vec::new(),
            config: None,
            roots: vec!["Cargo.toml".into()],
        };
        let root = config.root_for(&deep.join("a.rs"), dir.path());
        assert_eq!(root, project, "the marker's directory wins over the editor's root");
    }

    #[test]
    fn an_earlier_marker_beats_a_nearer_one() {
        // The shape of a cargo workspace: the lockfile is at the root, the member has only a
        // manifest. Listing the lockfile first keeps every member on one server.
        let dir = tempfile::tempdir().expect("temp dir");
        let workspace = dir.path().join("workspace");
        let member = workspace.join("crates").join("member");
        std::fs::create_dir_all(member.join("src")).expect("dirs");
        std::fs::write(workspace.join("Cargo.toml"), "[workspace]").expect("root manifest");
        std::fs::write(workspace.join("Cargo.lock"), "").expect("lockfile");
        std::fs::write(member.join("Cargo.toml"), "[package]").expect("member manifest");

        let config = ServerConfig {
            command: "rust-analyzer".into(),
            args: Vec::new(),
            config: None,
            roots: vec!["Cargo.lock".into(), "Cargo.toml".into()],
        };
        assert_eq!(
            config.root_for(&member.join("src").join("lib.rs"), dir.path()),
            workspace,
            "the workspace root wins over the member the file sits in"
        );
    }

    #[test]
    fn a_crate_outside_the_workspace_keeps_its_own_root() {
        // An excluded crate carries its own lockfile, which is exactly how it is told apart
        // from a member of the workspace above it.
        let dir = tempfile::tempdir().expect("temp dir");
        let workspace = dir.path().join("workspace");
        let excluded = workspace.join("plugins").join("thing");
        std::fs::create_dir_all(excluded.join("src")).expect("dirs");
        std::fs::write(workspace.join("Cargo.lock"), "").expect("workspace lockfile");
        std::fs::write(excluded.join("Cargo.lock"), "").expect("own lockfile");
        std::fs::write(excluded.join("Cargo.toml"), "[package]").expect("own manifest");

        let config = ServerConfig {
            command: "rust-analyzer".into(),
            args: Vec::new(),
            config: None,
            roots: vec!["Cargo.lock".into(), "Cargo.toml".into()],
        };
        assert_eq!(config.root_for(&excluded.join("src").join("lib.rs"), dir.path()), excluded);
    }

    #[test]
    fn a_file_outside_any_project_falls_back_to_the_editor_root() {
        let dir = tempfile::tempdir().expect("temp dir");
        let config = ServerConfig {
            command: "rust-analyzer".into(),
            args: Vec::new(),
            config: None,
            roots: vec!["Cargo.toml".into()],
        };
        assert_eq!(config.root_for(&dir.path().join("loose.rs"), dir.path()), dir.path());
    }

    #[test]
    fn a_server_with_no_markers_takes_the_editor_root_as_is() {
        let config =
            ServerConfig { command: "x".into(), args: Vec::new(), config: None, roots: Vec::new() };
        let fallback = Path::new("/work");
        assert_eq!(config.root_for(Path::new("/work/deep/a.rs"), fallback), fallback);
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
    fn the_built_in_languages_file_wires_rust_to_rust_analyzer() {
        let config = Config::from_toml(&keydo_loader::config::default_lang_config());
        let servers = config.servers_for("rust");
        assert_eq!(servers.len(), 1, "runtime/languages.toml configures rust-analyzer");
        assert_eq!(servers[0].1.command, "rust-analyzer");
    }
}
