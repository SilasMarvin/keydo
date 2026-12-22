use std::path::PathBuf;

use directories::ProjectDirs;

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

/// Returns the user runtime directory.
pub fn user_runtime_dir() -> PathBuf {
    config_dir().join("runtime")
}

/// Returns the cache runtime directory for build artifacts.
pub fn cache_runtime_dir() -> PathBuf {
    cache_dir().join("runtime")
}
