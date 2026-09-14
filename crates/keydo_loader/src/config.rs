use std::path::PathBuf;
use std::str::from_utf8;

use directories::ProjectDirs;
use snafu::Location;
use snafu::ResultExt;
use snafu::Snafu;
use tracing::info;

/// Default built-in languages.toml.
pub fn default_lang_config() -> toml::Value {
    let default_config = include_bytes!("../../../runtime/languages.toml");
    toml::from_str(from_utf8(default_config).unwrap())
        .expect("Could not parse built-in languages.toml to valid toml")
}

#[derive(Debug, Snafu)]
#[snafu(visibility(pub))]
pub enum ConfigError {
    #[snafu(display("Failed to read {}", path.display()))]
    ReadConfig {
        path: PathBuf,
        source: std::io::Error,
        #[snafu(implicit)]
        location: Location,
    },

    #[snafu(display("Failed to parse {}", path.display()))]
    ParseConfig {
        path: PathBuf,
        #[snafu(source(from(toml::de::Error, Box::new)))]
        source: Box<toml::de::Error>,
        #[snafu(implicit)]
        location: Location,
    },
}

/// User configured languages.toml file, merged with the default config.
pub fn user_lang_config() -> Result<toml::Value, ConfigError> {
    let user_config = config_dir().join("languages.toml");
    let config = if user_config.exists() {
        info!("Using user supplied language configuration: {user_config:?}");
        let contents = std::fs::read_to_string(&user_config)
            .context(ReadConfigSnafu { path: user_config.clone() })?;
        let user: toml::Value =
            toml::from_str(&contents).context(ParseConfigSnafu { path: user_config.clone() })?;
        let default = default_lang_config();
        let mut merged = crate::merge_toml_values(default.clone(), user.clone(), 3);
        deepen_server_settings(&default, &user, &mut merged);
        merged
    } else {
        info!("Falling back to default language configuration");
        default_lang_config()
    };

    Ok(config)
}

/// Re-merges each server's `config` table all the way down.
///
/// [`merge_toml_values`](crate::merge_toml_values) stops three levels in, which is what keeps a
/// language's `file_types` a replacement rather than an append. A server's settings sit at
/// exactly that floor, so without this a user who sets one of them replaces the whole table and
/// silently switches off every setting the editor ships turned on.
fn deepen_server_settings(default: &toml::Value, user: &toml::Value, merged: &mut toml::Value) {
    let Some(servers) = merged.get_mut("language-server").and_then(toml::Value::as_table_mut)
    else {
        return;
    };
    for (name, server) in servers.iter_mut() {
        let settings = |source: &toml::Value| -> Option<toml::Value> {
            source.get("language-server")?.get(name)?.get("config").cloned()
        };
        // Only both sides having settings is a case the shallow merge got wrong; one side or
        // neither already came through whole.
        let (Some(default), Some(user)) = (settings(default), settings(user)) else {
            continue;
        };
        if let Some(table) = server.as_table_mut() {
            table.insert("config".to_string(), merge_tables(&default, &user));
        }
    }
}

/// Merges `right` over `left`, recursing for as long as both sides are tables. Anything else —
/// a scalar, an array, a type that changed — is `right` outright.
fn merge_tables(left: &toml::Value, right: &toml::Value) -> toml::Value {
    let (toml::Value::Table(left), toml::Value::Table(right)) = (left, right) else {
        return right.clone();
    };
    let mut merged = left.clone();
    for (key, value) in right {
        let combined = match merged.get(key) {
            Some(existing) => merge_tables(existing, value),
            None => value.clone(),
        };
        merged.insert(key.clone(), combined);
    }
    toml::Value::Table(merged)
}

const QUALIFIER: &str = "com";
const ORGANIZATION: &str = "keydo";
const APPLICATION: &str = "keydo";

fn project_dirs() -> Option<ProjectDirs> {
    ProjectDirs::from(QUALIFIER, ORGANIZATION, APPLICATION)
}

pub fn fallback_base_dir() -> PathBuf {
    std::env::temp_dir().join("keydo")
}

/// Returns the directory for runtime state (logs, etc.).
pub fn state_dir() -> PathBuf {
    project_dirs()
        .and_then(|dirs| dirs.state_dir().map(PathBuf::from))
        .or_else(|| project_dirs().map(|dirs| dirs.data_dir().to_path_buf()))
        .unwrap_or_else(fallback_base_dir)
}

/// Returns the directory for cacheable artifacts.
pub fn cache_dir() -> PathBuf {
    project_dirs()
        .map(|dirs| dirs.cache_dir().to_path_buf())
        .unwrap_or_else(|| fallback_base_dir().join("cache"))
}

/// Returns the directory for user configuration.
pub fn config_dir() -> PathBuf {
    project_dirs()
        .map(|dirs| dirs.config_dir().to_path_buf())
        .unwrap_or_else(|| fallback_base_dir().join("config"))
}

/// Returns the default log file path.
pub fn default_log_path() -> PathBuf {
    state_dir().join("keydo.log")
}

/// Returns the target directory for build artifacts.
pub fn install_target_dir() -> PathBuf {
    cache_dir().join("install")
}

/// Returns the default theme search directories.
pub fn default_theme_dirs() -> Vec<PathBuf> {
    vec![config_dir().join("runtime/themes")]
}

/// Returns the user runtime directory.
pub fn user_runtime_dir() -> PathBuf {
    config_dir().join("runtime")
}

/// Returns the cache runtime directory for build artifacts.
pub fn cache_runtime_dir() -> PathBuf {
    cache_dir().join("runtime")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn toml(text: &str) -> toml::Value {
        toml::from_str(text).expect("valid toml")
    }

    /// The case the shallow merge gets wrong: a user setting one server option used to drop
    /// every option shipped alongside it.
    #[test]
    fn a_users_server_setting_joins_the_shipped_ones_rather_than_replacing_them() {
        let default = toml(
            r#"
            [language-server.rust-analyzer]
            command = "rust-analyzer"

            [language-server.rust-analyzer.config]
            diagnostics.experimental.enable = true
            "#,
        );
        let user = toml(
            r#"
            [language-server.rust-analyzer.config]
            check.command = "clippy"
            "#,
        );

        let mut merged = crate::merge_toml_values(default.clone(), user.clone(), 3);
        deepen_server_settings(&default, &user, &mut merged);

        let settings = &merged["language-server"]["rust-analyzer"]["config"];
        assert_eq!(settings["check"]["command"].as_str(), Some("clippy"), "the user's setting");
        assert_eq!(
            settings["diagnostics"]["experimental"]["enable"].as_bool(),
            Some(true),
            "and the one it was shipped with"
        );
    }

    #[test]
    fn a_user_still_overrides_a_shipped_setting_of_the_same_name() {
        let default = toml(
            r#"
            [language-server.rust-analyzer.config]
            diagnostics.experimental.enable = true
            "#,
        );
        let user = toml(
            r#"
            [language-server.rust-analyzer.config]
            diagnostics.experimental.enable = false
            "#,
        );

        let mut merged = crate::merge_toml_values(default.clone(), user.clone(), 3);
        deepen_server_settings(&default, &user, &mut merged);

        assert_eq!(
            merged["language-server"]["rust-analyzer"]["config"]["diagnostics"]["experimental"]
                ["enable"]
                .as_bool(),
            Some(false)
        );
    }

    /// A list is a whole answer, not a set of additions: a user naming the arguments to a
    /// server means those, not those on the end of ours.
    #[test]
    fn an_array_inside_a_setting_is_replaced_rather_than_appended() {
        let default = toml(
            r#"[language-server.ra.config]
        cargo.features = ["a", "b"]
        "#,
        );
        let user = toml(
            r#"[language-server.ra.config]
        cargo.features = ["c"]
        "#,
        );

        let mut merged = crate::merge_toml_values(default.clone(), user.clone(), 3);
        deepen_server_settings(&default, &user, &mut merged);

        let features = merged["language-server"]["ra"]["config"]["cargo"]["features"]
            .as_array()
            .expect("an array");
        assert_eq!(features.len(), 1, "the user's list, not both lists");
    }

    /// A language's own keys still replace, which is what the shallow depth is there for.
    #[test]
    fn deepening_the_server_settings_leaves_the_rest_of_the_merge_alone() {
        let default = toml(
            r#"
            [[language]]
            name = "rust"
            file_types = ["rs"]
            "#,
        );
        let user = toml(
            r#"
            [[language]]
            name = "rust"
            file_types = ["rs", "rs.in"]
            "#,
        );

        let mut merged = crate::merge_toml_values(default.clone(), user.clone(), 3);
        deepen_server_settings(&default, &user, &mut merged);

        let types = merged["language"][0]["file_types"].as_array().expect("an array");
        assert_eq!(types.len(), 2, "replaced by the user's list, not appended to");
    }
}
