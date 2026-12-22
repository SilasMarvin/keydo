//! Text bundled with the editor. Compiled grammars always come from disk.

use std::borrow::Cow;
use std::fs;
use std::io;
use std::path::PathBuf;

// Keep the names separate so client diagnostics can look up queries without linking the text.
macro_rules! bundle {
    ($($path:literal,)*) => {
        static PATHS: &[&str] = &[$($path,)*];
        static TEXT: &[&str] = &[
            $(include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/runtime/", $path)),)*
        ];
    };
}

include!(concat!(env!("OUT_DIR"), "/assets.rs"));

/// Names of bundled themes, without reading or parsing any theme.
pub fn theme_names() -> impl Iterator<Item = &'static str> {
    PATHS.iter().filter_map(|path| path.strip_prefix("themes/")?.strip_suffix(".toml"))
}

/// The bundled theme before any filesystem overrides.
pub fn theme(name: &str) -> Option<&'static str> {
    let path = format!("themes/{name}.toml");
    PATHS.binary_search(&path.as_str()).ok().map(|index| TEXT[index])
}

#[derive(Debug)]
enum Query {
    File(String),
    Bundled(usize),
}

fn resolve(dirs: &[PathBuf], language: &str, filename: &str) -> io::Result<Option<Query>> {
    let path = format!("queries/{language}/{filename}");
    for dir in dirs {
        match fs::read_to_string(dir.join(&path)) {
            Ok(text) => return Ok(Some(Query::File(text))),
            Err(err)
                if matches!(err.kind(), io::ErrorKind::NotFound | io::ErrorKind::NotADirectory) =>
            {
                continue;
            }
            Err(err) => return Err(err),
        }
    }
    Ok(PATHS.binary_search(&path.as_str()).ok().map(Query::Bundled))
}

/// Source of the effective query, before compilation.
#[derive(Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum QuerySource {
    Bundled,
    File,
    Empty,
    Missing,
}

/// Inspects a query using the editor's override precedence.
pub fn query_source(language: &str, filename: &str) -> io::Result<QuerySource> {
    Ok(match resolve(crate::runtime_dirs(), language, filename)? {
        Some(Query::Bundled(_)) => QuerySource::Bundled,
        Some(Query::File(text)) if text.trim().is_empty() => QuerySource::Empty,
        Some(Query::File(_)) => QuerySource::File,
        None => QuerySource::Missing,
    })
}

/// Resolves query overrides against the text linked into the editor.
pub struct QueryLoader<'a> {
    dirs: &'a [PathBuf],
    text: &'static [&'static str],
}

impl Default for QueryLoader<'static> {
    fn default() -> Self {
        Self::new(crate::runtime_dirs())
    }
}

impl std::fmt::Debug for QueryLoader<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("QueryLoader").field("dirs", &self.dirs).finish_non_exhaustive()
    }
}

impl<'a> QueryLoader<'a> {
    /// Searches these directories in priority order before using the bundled text.
    pub fn new(dirs: &'a [PathBuf]) -> Self {
        Self { dirs, text: TEXT }
    }

    /// An empty override disables the corresponding query. Unreadable overrides report an error.
    pub fn read(&self, language: &str, filename: &str) -> io::Result<Option<Cow<'static, str>>> {
        Ok(match resolve(self.dirs, language, filename)? {
            Some(Query::Bundled(index)) => Some(Cow::Borrowed(self.text[index])),
            Some(Query::File(text)) => Some(Cow::Owned(text)),
            None => None,
        })
    }
}

#[cfg(test)]
mod tests;
