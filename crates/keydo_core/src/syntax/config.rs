use std::path::Path;
use std::path::PathBuf;

use serde::Deserialize;
use snafu::ResultExt;
use snafu::Snafu;

#[derive(Debug, Deserialize)]
pub struct Configuration {
    #[serde(default)]
    pub language: Vec<LanguageConfiguration>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct LanguageConfiguration {
    pub language_id: String,
    pub scope: String,
    #[serde(default)]
    pub file_types: Vec<FileType>,
    #[serde(default)]
    pub shebangs: Vec<String>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(untagged)]
pub enum FileType {
    Extension(String),
    Glob { glob: String },
}

#[derive(Debug, Snafu)]
#[snafu(visibility(pub))]
pub enum ConfigError {
    #[snafu(display("Failed to read languages config {}", path.display()))]
    Io {
        #[snafu(implicit)]
        location: snafu::Location,
        source: std::io::Error,
        path: PathBuf,
    },

    #[snafu(display("Failed to parse languages config {}", path.display()))]
    Toml {
        #[snafu(implicit)]
        location: snafu::Location,
        source: toml::de::Error,
        path: PathBuf,
    },
}

pub fn load_from_path(path: impl AsRef<Path>) -> Result<Configuration, ConfigError> {
    let path = path.as_ref();
    let contents =
        std::fs::read_to_string(path).with_context(|_| IoSnafu { path: path.to_path_buf() })?;
    toml::from_str(&contents).with_context(|_| TomlSnafu { path: path.to_path_buf() })
}
