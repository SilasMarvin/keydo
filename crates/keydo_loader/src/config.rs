use std::path::PathBuf;
use std::str::from_utf8;

use anyhow::Context;
use directories::ProjectDirs;

/// Default built-in languages.toml.
pub fn default_lang_config() -> toml::Value {
    let default_config = include_bytes!("../../../runtime/languages.toml");
    toml::from_str(from_utf8(default_config).unwrap())
        .expect("Could not parse built-in languages.toml to valid toml")
}

/// User configured languages.toml file, merged with the default config.
pub fn user_lang_config() -> Result<toml::Value, anyhow::Error> {
    let user_config = config_dir().join("languages.toml");
    let config = if user_config.exists() {
        let contents = std::fs::read_to_string(&user_config)
            .with_context(|| format!("Failed to read {}", user_config.display()))?;
        let user: toml::Value = toml::from_str(&contents)
            .with_context(|| format!("Failed to parse {}", user_config.display()))?;
        crate::merge_toml_values(default_lang_config(), user, 3)
    } else {
        default_lang_config()
    };

    Ok(config)
}

const QUALIFIER: &str = "com";
const ORGANIZATION: &str = "keydo";
const APPLICATION: &str = "keydo";

fn project_dirs() -> Option<ProjectDirs> {
    ProjectDirs::from(QUALIFIER, ORGANIZATION, APPLICATION)
}

fn fallback_base_dir() -> PathBuf {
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
