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

use anyhow::bail;
use keydo_core::catalog::Catalog;
use keydo_core::catalog::Catalogs;
use keydo_core::catalog::Entry;
use keydo_core::runtime::GlobalRuntime;
use keydo_core::syntax::config::LanguageConfig;
use serde_json::Value;

use crate::config::tokens::TokenRules;

mod bundled;
pub mod tokens;

/// The server for Rust.
pub const RUST_ANALYZER: &str = "rust-analyzer";
/// The server for Lean, `lake serve`.
pub const LEAN: &str = "lean";

/// How to start a language server, and how to draw what it says.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct ServerConfig {
    name: String,
    /// The binary, found on `PATH`. Keydo never downloads one.
    pub command: String,
    pub args: Vec<String>,
    /// Files that mark a project root, searched upward from the file, in the order given.
    pub roots: Vec<String>,
    /// Settings for the server itself, sent at startup as its `initializationOptions`. `Null`
    /// sends none.
    pub settings: Value,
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
            semantic_tokens: TokenRules::default(),
        }
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub(crate) fn initialization_options(&self) -> Option<Value> {
        (!self.settings.is_null()).then(|| self.settings.clone())
    }

    /// The root to start this server in for `file`, or `fallback` when no marker matches.
    pub(crate) fn root_for(&self, file: &Path, fallback: &Path) -> PathBuf {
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

impl Entry for ServerConfig {
    const KIND: &'static str = "language server";

    fn name(&self) -> &str {
        &self.name
    }

    fn bundled() -> Vec<Self> {
        bundled::servers()
    }

    fn validate(catalog: &Catalog<Self>, all: &Catalogs) -> anyhow::Result<()> {
        for server in catalog.iter() {
            if let Some(selector) = server.semantic_tokens.unreadable() {
                bail!("{} draws `{selector}`, which is not `type.modifier`", server.name);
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

#[cfg(test)]
mod tests;
