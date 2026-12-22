//! What a language is: the files it claims, its grammar and queries, and its editor settings.

use std::borrow::Cow;
use std::collections::HashMap;

use anyhow::bail;

use crate::catalog::Catalog;
use crate::catalog::Catalogs;
use crate::catalog::Entry;
use crate::indent::IndentSettings;
use crate::syntax::EditorConfigOverride;

mod bundled;

/// A language's definition.
///
/// ```
/// use keydo_core::syntax::config::Grammar;
/// use keydo_core::syntax::config::LanguageConfig;
///
/// let mut zig = LanguageConfig::new("zig");
/// zig.file_types = vec!["zig".into(), "zon".into()];
/// zig.grammar = Some(Grammar::git(
///     "zig",
///     "https://github.com/tree-sitter-grammars/tree-sitter-zig",
///     "6479aa13f32f701c383083d8b28360ebd682fb7d",
/// ));
/// // In a real project, `include_str!("../queries/zig/highlights.scm").into()`.
/// zig.queries.highlights = "(comment) @comment".into();
/// zig.language_servers = vec!["zls".into()];
/// ```
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct LanguageConfig {
    pub(crate) name: String,
    /// The parser. Without one the language is drawn as plain text.
    pub grammar: Option<Grammar>,
    /// The files in this language. Of two languages claiming one, the later in the catalog wins.
    pub file_types: Vec<FileType>,
    /// The interpreters whose scripts are in this language, such as `python`.
    pub shebangs: Vec<String>,
    /// Matches the names other languages embed this one by, beyond its own name.
    pub injection_regex: Option<String>,
    pub queries: Queries,
    pub editor: EditorConfigOverride,
    /// How it indents, part by part, where a file's `.editorconfig` and text say nothing.
    pub indent: IndentSettings,
    /// The tokens that start a line comment, for continuing and joining comment lines.
    pub comment_tokens: Vec<String>,
    /// The servers to run for it, by name, the preferred first. A language server plugin reads
    /// them; without one they do nothing.
    pub language_servers: Vec<String>,
}

impl LanguageConfig {
    /// A language that claims no files yet.
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            grammar: None,
            file_types: Vec::new(),
            shebangs: Vec::new(),
            injection_regex: None,
            queries: Queries::default(),
            editor: EditorConfigOverride::default(),
            indent: IndentSettings::default(),
            comment_tokens: Vec::new(),
            language_servers: Vec::new(),
        }
    }

    pub fn name(&self) -> &str {
        &self.name
    }
}

impl Entry for LanguageConfig {
    const KIND: &'static str = "language";

    fn name(&self) -> &str {
        &self.name
    }

    fn bundled() -> Vec<Self> {
        bundled::languages()
    }

    fn validate(catalog: &Catalog<Self>, _all: &Catalogs) -> anyhow::Result<()> {
        // Grammars are installed by name, so two sources under one would overwrite each other.
        let mut sources = HashMap::new();
        for language in catalog.iter() {
            let Some(grammar) = &language.grammar else { continue };
            let (first, source) =
                sources.entry(&grammar.name).or_insert((&language.name, &grammar.source));
            if *source != &grammar.source {
                bail!(
                    "{first} and {} build the grammar '{}' from different sources",
                    language.name,
                    grammar.name
                );
            }
        }
        Ok(())
    }
}

/// The files a language claims.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FileType {
    /// A file extension, without its dot.
    Extension(String),
    /// A pattern over the whole path, tried before any extension.
    Glob(String),
}

/// An extension.
impl From<&str> for FileType {
    fn from(extension: &str) -> Self {
        Self::Extension(extension.to_owned())
    }
}

/// A Tree-sitter parser, and where `kdc --grammar` gets its source.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Grammar {
    /// Names the installed library, and the parser function in it.
    pub name: String,
    pub source: GrammarSource,
}

impl Grammar {
    /// A grammar in the git repository at `remote`, at the commit whose full hash is `revision`.
    pub fn git(
        name: impl Into<String>,
        remote: impl Into<String>,
        revision: impl Into<String>,
    ) -> Self {
        let source =
            GrammarSource::Git { remote: remote.into(), revision: revision.into(), subpath: None };
        Self { name: name.into(), source }
    }

    /// A grammar whose source is already on disk at `path`.
    pub fn local(name: impl Into<String>, path: impl Into<String>) -> Self {
        Self { name: name.into(), source: GrammarSource::Local { path: path.into() } }
    }

    /// Finds a git grammar in `directory` of its repository. A local one already names its own.
    #[must_use]
    pub fn subpath(mut self, directory: impl Into<String>) -> Self {
        if let GrammarSource::Git { subpath, .. } = &mut self.source {
            *subpath = Some(directory.into());
        }
        self
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GrammarSource {
    Local { path: String },
    Git { remote: String, revision: String, subpath: Option<String> },
}

/// A language's Tree-sitter queries. An empty one is off.
#[derive(Clone, Debug, Default)]
#[non_exhaustive]
pub struct Queries {
    pub highlights: Query,
    /// Finds the other languages embedded in this one.
    pub injections: Query,
    /// Tells a file's own names apart, for `highlights` to use.
    pub locals: Query,
    /// Computes the indentation of new and reindented lines.
    pub indents: Query,
}

/// The text of a Tree-sitter query, compiled when a file first needs it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Query(Cow<'static, str>);

impl Query {
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Adds `patterns` after the ones here. Where two highlight the same text, the later wins.
    pub fn append(&mut self, patterns: &str) {
        let text = self.0.to_mut();
        text.push('\n');
        text.push_str(patterns);
    }
}

impl From<&'static str> for Query {
    fn from(text: &'static str) -> Self {
        Self(Cow::Borrowed(text))
    }
}

impl From<String> for Query {
    fn from(text: String) -> Self {
        Self(Cow::Owned(text))
    }
}

#[cfg(test)]
mod tests;
