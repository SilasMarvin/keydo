pub mod config;

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use ropey::RopeSlice;
use snafu::ResultExt;
use snafu::Snafu;

use crate::syntax::config::Configuration;
use crate::syntax::config::FileType;
use crate::syntax::config::LanguageConfiguration;

/// Indicates which highlight should be applied to a region of source code.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct Highlight(pub usize);

/// Represents a single step in rendering a syntax-highlighted document.
#[derive(Copy, Clone, Debug)]
pub enum HighlightEvent {
    Source { start: usize, end: usize },
    HighlightStart(Highlight),
    HighlightEnd,
}

/// Optional overrides for language-specific editor behavior.
///
/// Fields mirror [`crate::settings::EditorSettings`]; use `None` to inherit the global value.
#[derive(Debug, Clone, Default)]
pub struct EditorSettingsOverride {
    /// Override `EditorSettings::indent_with_tabs`.
    pub indent_with_tabs: Option<bool>,
    /// Override `EditorSettings::tab_width`.
    pub tab_width: Option<u16>,
    /// Override `EditorSettings::text_width`.
    pub text_width: Option<u16>,
    /// Override `EditorSettings::soft_wrap`.
    pub soft_wrap: Option<SoftWrapSettingsOverride>,
}

/// Optional overrides for [`crate::settings::SoftWrapSettings`].
#[derive(Debug, Clone, Default)]
pub struct SoftWrapSettingsOverride {
    /// Override `SoftWrapSettings::enable`.
    pub enable: Option<bool>,
    /// Override `SoftWrapSettings::max_wrap`.
    pub max_wrap: Option<u16>,
    /// Override `SoftWrapSettings::max_indent_retain`.
    pub max_indent_retain: Option<u16>,
    /// Override `SoftWrapSettings::wrap_indicator`.
    pub wrap_indicator: Option<String>,
    /// Override `SoftWrapSettings::wrap_at_text_width`.
    pub wrap_at_text_width: Option<bool>,
}

#[derive(Clone, Debug, Default)]
pub struct LanguageSettings {
    /// Per-language overrides for [`crate::settings::EditorSettings`].
    pub editor: EditorSettingsOverride,
}

#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash)]
pub struct LanguageId(u32);

impl LanguageId {
    fn idx(self) -> usize {
        self.0 as usize
    }
}

#[derive(Debug)]
pub struct LanguageData {
    config: Arc<LanguageConfiguration>,
}

impl LanguageData {
    fn new(config: LanguageConfiguration) -> Self {
        Self { config: Arc::new(config) }
    }

    pub fn config(&self) -> &Arc<LanguageConfiguration> {
        &self.config
    }

    pub fn reconfigure(&self, _scopes: &[String]) {}
}

#[derive(Debug, Default)]
pub struct Loader {
    languages: Vec<LanguageData>,
    languages_by_extension: HashMap<String, LanguageId>,
    languages_by_shebang: HashMap<String, LanguageId>,
    languages_glob_matcher: FileTypeGlobMatcher,
    scopes: Vec<String>,
}

pub type LoaderError = globset::Error;

#[derive(Debug, Snafu)]
#[snafu(visibility(pub))]
pub enum SyntaxLoaderError {
    #[snafu(display("Failed to load languages configuration"))]
    Config { source: config::ConfigError },

    #[snafu(display("Failed to build language glob matcher"))]
    Globset { source: globset::Error },
}

impl Loader {
    pub fn new(config: Configuration) -> Result<Self, LoaderError> {
        let mut languages = Vec::with_capacity(config.language.len());
        let mut languages_by_extension = HashMap::new();
        let mut languages_by_shebang = HashMap::new();
        let mut file_type_globs = Vec::new();

        for config in config.language {
            let language = LanguageId(languages.len() as u32);

            for file_type in &config.file_types {
                match file_type {
                    FileType::Extension(extension) => {
                        languages_by_extension.insert(extension.clone(), language);
                    }
                    FileType::Glob { glob } => {
                        file_type_globs.push(FileTypeGlob::new(glob.clone(), language)?);
                    }
                }
            }
            for shebang in &config.shebangs {
                languages_by_shebang.insert(shebang.clone(), language);
            }

            languages.push(LanguageData::new(config));
        }

        Ok(Self {
            languages,
            languages_by_extension,
            languages_by_shebang,
            languages_glob_matcher: FileTypeGlobMatcher::new(file_type_globs)?,
            scopes: Vec::new(),
        })
    }

    pub fn language(&self, lang: LanguageId) -> &LanguageData {
        &self.languages[lang.idx()]
    }

    pub fn language_for_filename(&self, path: &Path) -> Option<LanguageId> {
        self.languages_glob_matcher.language_for_path(path).or_else(|| {
            path.extension()
                .and_then(|extension| extension.to_str())
                .and_then(|extension| self.languages_by_extension.get(extension).copied())
        })
    }

    pub fn language_for_shebang(&self, text: RopeSlice) -> Option<LanguageId> {
        let line = text.lines().next()?;
        let line = line.to_string();
        let marker = shebang_marker(&line)?;
        self.languages_by_shebang.get(marker).copied()
    }

    pub fn scopes(&self) -> &[String] {
        &self.scopes
    }

    pub fn set_scopes(&mut self, scopes: Vec<String>) {
        self.scopes = scopes;
        for data in &self.languages {
            data.reconfigure(&self.scopes);
        }
    }
}

pub fn load_loader(path: impl AsRef<Path>) -> Result<Loader, SyntaxLoaderError> {
    let config = config::load_from_path(path).context(ConfigSnafu)?;
    Loader::new(config).context(GlobsetSnafu)
}

fn shebang_marker(line: &str) -> Option<&str> {
    let line = line.trim_start();
    let rest = line.strip_prefix("#!")?.trim_start();
    if rest.is_empty() {
        return None;
    }

    let mut parts = rest.split_whitespace();
    let token = parts.next()?;
    let mut marker = token.rsplit('/').next().unwrap_or(token);

    if marker == "env" {
        for token in parts {
            if token.starts_with('-') {
                continue;
            }
            marker = token.rsplit('/').next().unwrap_or(token);
            return Some(marker);
        }
        return None;
    }

    Some(marker)
}

#[derive(Debug)]
struct FileTypeGlob {
    glob: globset::Glob,
    language: LanguageId,
}

impl FileTypeGlob {
    fn new(glob: String, language: LanguageId) -> Result<Self, globset::Error> {
        let glob = globset::Glob::new(&glob)?;
        Ok(Self { glob, language })
    }
}

#[derive(Debug, Default)]
struct FileTypeGlobMatcher {
    matcher: globset::GlobSet,
    file_types: Vec<FileTypeGlob>,
}

impl FileTypeGlobMatcher {
    fn new(file_types: Vec<FileTypeGlob>) -> Result<Self, globset::Error> {
        let mut builder = globset::GlobSetBuilder::new();
        for file_type in &file_types {
            builder.add(file_type.glob.clone());
        }

        Ok(Self { matcher: builder.build()?, file_types })
    }

    fn language_for_path(&self, path: &Path) -> Option<LanguageId> {
        self.matcher
            .matches(path)
            .iter()
            .filter_map(|idx| self.file_types.get(*idx))
            .max_by_key(|file_type| file_type.glob.glob().len())
            .map(|file_type| file_type.language)
    }
}
