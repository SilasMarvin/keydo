//! Language server definitions.
//!
//! [`ServerConfig`] says how to start a server. A language names the servers it wants in
//! [`LanguageConfig::language_servers`]. Both are catalog entries, so a plugin or the editor's
//! `main.rs` adds and edits them through `catalog_mut`. See [`keydo_core::catalog`].
//!
//! ```
//! use keydo_core::catalog::CatalogError;
//! use keydo_core::catalog::Catalogs;
//! use keydo_core::syntax::config::LanguageConfig;
//! use keydo_lsp::config::RUST_ANALYZER;
//! use keydo_lsp::config::ServerConfig;
//!
//! # fn edit(catalogs: &mut Catalogs) -> Result<(), CatalogError> {
//! let rust_analyzer = catalogs.catalog_mut::<ServerConfig>().get_mut(RUST_ANALYZER)?;
//! rust_analyzer.settings["check"]["command"] = "clippy".into();
//!
//! let mut pyright = ServerConfig::new("pyright", "pyright-langserver");
//! pyright.args = vec!["--stdio".into()];
//! pyright.roots = vec!["pyproject.toml".into(), "setup.py".into(), ".git".into()];
//! catalogs.catalog_mut().add(pyright)?;
//! let python = catalogs.catalog_mut::<LanguageConfig>().get_mut("python")?;
//! python.language_servers = vec!["pyright".into()];
//! # Ok(())
//! # }
//! # edit(&mut Catalogs::new()).unwrap();
//! ```

use std::path::Path;
use std::path::PathBuf;
use std::time::Duration;

use anyhow::bail;
use globset::Glob;
use globset::GlobMatcher;
use keydo_core::catalog::Catalog;
use keydo_core::catalog::Catalogs;
use keydo_core::catalog::Entry;
use keydo_core::runtime::GlobalRuntime;
use keydo_core::syntax::config::LanguageConfig;
use serde_json::Value;
use serde_json::json;

use crate::config::tokens::TokenRules;

pub mod tokens;

/// The bundled Rust server.
pub const RUST_ANALYZER: &str = "rust-analyzer";
/// The bundled Lean server, `lake serve`.
pub const LEAN: &str = "lean";

const STARTUP_TIMEOUT: Duration = Duration::from_secs(30);

/// How to start a language server, and how to draw what it says.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct ServerConfig {
    name: String,
    /// The binary, found on `PATH`. Keydo never downloads one.
    pub command: String,
    pub args: Vec<String>,
    /// Files or directories that mark a project root, searched upward from the file, in the order
    /// given. One with any of `*?[{` is a glob over the names in each directory, such as `*.sln`.
    pub roots: Vec<String>,
    /// Settings for the server itself, sent at startup as its `initializationOptions` and in
    /// `workspace/didChangeConfiguration`. `Null` sends neither. A server that asks for its
    /// configuration is given the part under the dotted section it names, or `null`.
    pub settings: Value,
    /// How long the server gets to answer `initialize` before it is given up on. 30 seconds
    /// unless set.
    pub startup_timeout: Duration,
    /// How the server's semantic tokens are drawn, over the standard types.
    pub semantic_tokens: TokenRules,
}

impl ServerConfig {
    /// A server started by running `command`, which must be on `PATH`.
    pub fn new(name: impl Into<String>, command: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            command: command.into(),
            args: Vec::new(),
            roots: Vec::new(),
            settings: Value::Null,
            startup_timeout: STARTUP_TIMEOUT,
            semantic_tokens: TokenRules::default(),
        }
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// The settings to send, if there are any.
    pub(crate) fn settings(&self) -> Option<Value> {
        (!self.settings.is_null()).then(|| self.settings.clone())
    }

    /// The root to start this server in for `file`, or `fallback` when no marker matches.
    pub(crate) fn root_for(&self, file: &Path, fallback: &Path) -> PathBuf {
        // An invalid marker stopped the editor from being built.
        let markers = self.roots.iter().filter_map(|marker| Marker::read(marker).ok());
        for marker in markers {
            if let Some(root) = file.ancestors().skip(1).find(|dir| marker.is_in(dir)) {
                return root.to_path_buf();
            }
        }
        fallback.to_path_buf()
    }
}

/// One of [`ServerConfig::roots`], read.
enum Marker<'a> {
    /// A path from the root, which may name a directory.
    Path(&'a str),
    /// Matches the name of something in the root.
    Name(GlobMatcher),
}

impl<'a> Marker<'a> {
    fn read(marker: &'a str) -> anyhow::Result<Self> {
        if !marker.contains(['*', '?', '[', '{']) {
            return Ok(Self::Path(marker));
        }
        if marker.contains('/') {
            bail!("a glob matches one name, so it cannot contain `/`");
        }
        Ok(Self::Name(Glob::new(marker)?.compile_matcher()))
    }

    fn is_in(&self, dir: &Path) -> bool {
        match self {
            Self::Path(path) => dir.join(path).exists(),
            Self::Name(glob) => std::fs::read_dir(dir).is_ok_and(|entries| {
                entries.flatten().any(|entry| glob.is_match(entry.file_name()))
            }),
        }
    }
}

impl Entry for ServerConfig {
    const KIND: &'static str = "language server";

    fn name(&self) -> &str {
        &self.name
    }

    fn bundled() -> Vec<Self> {
        vec![rust_analyzer(), lean()]
    }

    fn validate(catalog: &Catalog<Self>, all: &Catalogs) -> anyhow::Result<()> {
        for server in catalog.iter() {
            if let Some(selector) = server.semantic_tokens.unreadable() {
                bail!("{} draws `{selector}`, which is not `type.modifier`", server.name);
            }
            for marker in &server.roots {
                if let Err(err) = Marker::read(marker) {
                    bail!("{} has the root marker `{marker}`: {err}", server.name);
                }
            }
        }
        for language in all.catalog::<LanguageConfig>().into_iter().flat_map(Catalog::iter) {
            for name in &language.language_servers {
                if let Err(unknown) = catalog.get(name) {
                    bail!("{} asks for a server that is not defined: {unknown}", language.name());
                }
            }
        }
        Ok(())
    }
}

/// What `settings` holds under a dotted `section`, or `Null`. No section is all of them, and so
/// is an empty one, which vscode-eslint sends.
pub(crate) fn section(settings: &Value, section: Option<&str>) -> Value {
    let mut keys = section.unwrap_or_default().split('.').filter(|key| !key.is_empty());
    keys.try_fold(settings, |within, key| within.get(key)).cloned().unwrap_or_default()
}

/// The server named `name` in this editor.
pub(crate) fn server<'a>(runtime: &'a GlobalRuntime, name: &str) -> Option<&'a ServerConfig> {
    runtime.catalog::<ServerConfig>()?.get(name).ok()
}

/// The servers `language` asks for, the preferred first.
pub(crate) fn servers_for(runtime: &GlobalRuntime, language: &str) -> Vec<ServerConfig> {
    let language = runtime.catalog::<LanguageConfig>().and_then(|all| all.get(language).ok());
    language
        .into_iter()
        .flat_map(|language| &language.language_servers)
        .filter_map(|name| server(runtime, name).cloned())
        .collect()
}

fn rust_analyzer() -> ServerConfig {
    let mut server = ServerConfig::new(RUST_ANALYZER, "rust-analyzer");
    server.roots = vec!["Cargo.lock".into(), "Cargo.toml".into()];
    // It asks for a `rust-analyzer` section too, and keeps these when told there is none.
    server.settings = json!({ "diagnostics": { "experimental": { "enable": true } } });

    // rust-analyzer's own token types and modifiers, over the standard ones.
    let tokens = &mut server.semantic_tokens;
    tokens.draw("typeAlias", "type");
    tokens.draw("union", "type");
    tokens.draw("attribute", "attribute");
    tokens.draw("builtinAttribute", "attribute");
    tokens.draw("derive", "attribute");
    tokens.draw("deriveHelper", "attribute");
    tokens.draw("procMacro", "function.macro");
    tokens.draw("toolModule", "namespace");
    tokens.draw("builtinType", "type.builtin");
    tokens.draw("selfKeyword", "variable.builtin");
    tokens.draw("selfTypeKeyword", "type.builtin");
    tokens.draw("lifetime", "label");
    tokens.draw("const", "constant");
    tokens.draw("constParameter", "constant");
    tokens.draw("static", "constant");
    tokens.draw("boolean", "constant.builtin.boolean");
    tokens.draw("formatSpecifier", "string.special");
    tokens.draw("character", "constant.character");
    tokens.draw("escapeSequence", "constant.character.escape");
    tokens.draw("macroBang", "function.macro");
    tokens.draw("attributeBracket", "attribute");
    // Sent only with rust-analyzer's `semanticHighlighting.operator.specialization` on.
    tokens.draw("arithmetic", "operator");
    tokens.draw("bitwise", "operator");
    tokens.draw("comparison", "operator");
    tokens.draw("logical", "operator");
    tokens.draw("negation", "operator");
    // Sent only with rust-analyzer's `semanticHighlighting.punctuation` on.
    tokens.draw("punctuation", "punctuation");
    tokens.draw("angle", "punctuation.bracket");
    tokens.draw("brace", "punctuation.bracket");
    tokens.draw("bracket", "punctuation.bracket");
    tokens.draw("parenthesis", "punctuation.bracket");
    tokens.draw("colon", "punctuation.delimiter");
    tokens.draw("comma", "punctuation.delimiter");
    tokens.draw("dot", "punctuation.delimiter");
    tokens.draw("semicolon", "punctuation.delimiter");
    // Names rust-analyzer could not resolve or classify; the grammar's guess stands.
    tokens.leave("generic");
    tokens.leave("unresolvedReference");
    tokens.leave("invalidEscapeSequence");
    tokens.refine("keyword.controlFlow", "keyword.control");
    // Code in doc comments; the grammar draws the comment whole.
    tokens.leave("*.injected");
    tokens.leave("keyword.controlFlow.injected");
    server
}

fn lean() -> ServerConfig {
    let mut server = ServerConfig::new(LEAN, "lake");
    server.args = vec!["serve".into()];
    server.roots = vec!["lakefile.lean".into(), "lakefile.toml".into()];
    server.semantic_tokens.draw("leanSorryLike", "keyword.control.exception");
    server
}

#[cfg(test)]
mod tests;
