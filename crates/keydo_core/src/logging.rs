//! The editor's logging settings, which the binary that runs the engine installs.

use std::path::PathBuf;

/// Where the editor logs, and which events it keeps.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct LoggingConfig {
    /// The file the log is written to.
    pub path: PathBuf,
    /// A `tracing` filter, such as `info` or `keydo_lsp=debug`.
    pub filter: String,
}

impl LoggingConfig {
    /// Logs to `path`, keeping the events `filter` selects. The filter is not checked here; the
    /// binary that installs it reports one that does not parse.
    pub fn new(path: PathBuf, filter: String) -> Self {
        Self { path, filter }
    }

    /// The filter in `KEYDO_LOG` and the file in `KEYDO_LOG_PATH`, each defaulting when unset:
    /// to `info`, and to the log in Keydo's state directory.
    pub fn from_env() -> Self {
        let filter = std::env::var("KEYDO_LOG").unwrap_or_else(|_| "info".to_string());
        let path = std::env::var("KEYDO_LOG_PATH")
            .map(PathBuf::from)
            .unwrap_or_else(|_| keydo_loader::config::default_log_path());
        Self { path, filter }
    }
}
