//! The named definitions an editor starts with, open to change until it is built.
//!
//! A [`Catalog`] holds one kind of [`Entry`]: themes, languages, or a kind a plugin defines. It
//! starts with the kind's bundled entries. Plugins and the editor's `main.rs` add to it and edit it
//! through `catalog_mut`, on the registrar and the builder. Each edit applies at once, so an edit
//! to what a plugin adds goes after adding the plugin.
//!
//! Building the editor validates every catalog and freezes them all. From then on
//! [`GlobalRuntime::catalog`](crate::runtime::GlobalRuntime::catalog) reads them. A plugin reads
//! there rather than in `setup`, which runs before later edits.
//!
//! ```
//! use keydo_core::catalog::Catalogs;
//! use keydo_core::plugin::deps::ratatui::style::Color;
//! use keydo_core::syntax::config::LanguageConfig;
//! use keydo_core::theme::NOCTIS_BORDO;
//! use keydo_core::theme::Theme;
//!
//! # fn edit(catalogs: &mut Catalogs) -> Result<(), keydo_core::catalog::CatalogError> {
//! let themes = catalogs.catalog_mut::<Theme>();
//! themes.get_mut(NOCTIS_BORDO)?.set_syntax("keyword", Color::from_u32(0xf7ab72));
//!
//! let rust = catalogs.catalog_mut::<LanguageConfig>().get_mut("rust")?;
//! rust.queries.highlights.append("(macro_invocation) @function.macro");
//! # Ok(())
//! # }
//! # edit(&mut Catalogs::new()).unwrap();
//! ```

use std::any::Any;
use std::any::TypeId;
use std::collections::HashSet;

use indexmap::IndexMap;
use snafu::ResultExt;
use snafu::Snafu;

use crate::syntax::config::LanguageConfig;
use crate::theme::Theme;

/// A kind of definition a [`Catalog`] holds.
pub trait Entry: Sized + Send + Sync + 'static {
    /// What an entry is called in errors, such as `theme`.
    const KIND: &'static str;

    /// The name it is looked up by, unique in its catalog.
    fn name(&self) -> &str;

    /// The entries every editor starts with.
    fn bundled() -> Vec<Self>;

    /// Checks the finished catalog when the editor is built. `all` holds the other kinds.
    fn validate(catalog: &Catalog<Self>, all: &Catalogs) -> anyhow::Result<()> {
        let _ = (catalog, all);
        Ok(())
    }
}

#[derive(Debug, Snafu)]
#[non_exhaustive]
pub enum CatalogError {
    #[snafu(display("There is already a {kind} named '{name}'"))]
    #[non_exhaustive]
    Taken { kind: &'static str, name: String },

    #[snafu(display("There is no {kind} named '{name}'{}", suggest(name, known)))]
    #[non_exhaustive]
    Unknown { kind: &'static str, name: String, known: Vec<String> },

    #[snafu(display("Invalid {kind}: {source}"))]
    #[non_exhaustive]
    Invalid {
        kind: &'static str,
        #[snafu(source(from(anyhow::Error, anyhow::Error::into_boxed_dyn_error)))]
        source: Box<dyn std::error::Error + Send + Sync>,
    },
}

/// The names `name` may have meant: all of a short list, or the closest in a long one.
pub(crate) fn suggest(name: &str, known: &[String]) -> String {
    const ALL: usize = 10;
    const CLOSE: f64 = 0.8;
    if known.len() <= ALL {
        return format!(" (known: {})", known.join(", "));
    }
    let closest = known
        .iter()
        .map(|other| (strsim::jaro_winkler(name, other), other))
        .max_by(|(a, _), (b, _)| a.total_cmp(b));
    match closest {
        Some((score, other)) if score >= CLOSE => format!("; did you mean '{other}'?"),
        _ => String::new(),
    }
}

/// Every definition of one kind, by name. See the [module docs](self).
#[derive(Debug, Clone)]
pub struct Catalog<T> {
    entries: Vec<T>,
}

impl<T: Entry> Catalog<T> {
    fn bundled() -> Self {
        Self { entries: T::bundled() }
    }

    fn position(&self, name: &str) -> Result<usize, CatalogError> {
        self.entries.iter().position(|entry| entry.name() == name).ok_or_else(|| {
            let known = self.iter().map(|entry| entry.name().to_owned()).collect();
            CatalogError::Unknown { kind: T::KIND, name: name.to_owned(), known }
        })
    }

    /// Adds `entry`, whose name must be new.
    pub fn add(&mut self, entry: T) -> Result<(), CatalogError> {
        if self.position(entry.name()).is_ok() {
            return TakenSnafu { kind: T::KIND, name: entry.name() }.fail();
        }
        self.entries.push(entry);
        Ok(())
    }

    /// Adds `entry`, in place of any other of its name.
    ///
    /// A plugin that ships a definition uses this rather than [`add`](Self::add), so it keeps
    /// working if Keydo later bundles one of the same name.
    pub fn set(&mut self, entry: T) {
        self.entries.retain(|other| other.name() != entry.name());
        self.entries.push(entry);
    }

    pub fn get(&self, name: &str) -> Result<&T, CatalogError> {
        self.position(name).map(|at| &self.entries[at])
    }

    pub fn get_mut(&mut self, name: &str) -> Result<&mut T, CatalogError> {
        self.position(name).map(|at| &mut self.entries[at])
    }

    pub fn remove(&mut self, name: &str) -> Result<T, CatalogError> {
        self.position(name).map(|at| self.entries.remove(at))
    }

    /// Every entry, in the order they were added.
    pub fn iter(&self) -> impl Iterator<Item = &T> {
        self.entries.iter()
    }
}

trait AnyCatalog: Any + Send + Sync {
    fn validate(&self, all: &Catalogs) -> Result<(), CatalogError>;
}

impl<T: Entry> AnyCatalog for Catalog<T> {
    fn validate(&self, all: &Catalogs) -> Result<(), CatalogError> {
        // An entry edited in place can be swapped for one of another name.
        let mut seen = HashSet::new();
        if let Some(twice) = self.iter().find(|entry| !seen.insert(entry.name())) {
            return TakenSnafu { kind: T::KIND, name: twice.name() }.fail();
        }
        T::validate(self, all).context(InvalidSnafu { kind: T::KIND })
    }
}

/// One [`Catalog`] of each kind.
pub struct Catalogs {
    by_kind: IndexMap<TypeId, Box<dyn AnyCatalog>>,
}

impl Default for Catalogs {
    fn default() -> Self {
        Self::new()
    }
}

impl Catalogs {
    /// The themes and languages bundled with Keydo.
    pub fn new() -> Self {
        let mut catalogs = Self { by_kind: IndexMap::new() };
        catalogs.catalog_mut::<Theme>();
        catalogs.catalog_mut::<LanguageConfig>();
        catalogs
    }

    /// The catalog of `T`, which the first call for a kind starts with its bundled entries.
    pub fn catalog_mut<T: Entry>(&mut self) -> &mut Catalog<T> {
        let catalog = self
            .by_kind
            .entry(TypeId::of::<T>())
            .or_insert_with(|| Box::new(Catalog::<T>::bundled()));
        (catalog.as_mut() as &mut dyn Any)
            .downcast_mut()
            .expect("a catalog is keyed by the type it holds")
    }

    /// The catalog of `T`, or `None` when nothing in this editor called for one.
    pub fn catalog<T: Entry>(&self) -> Option<&Catalog<T>> {
        (self.by_kind.get(&TypeId::of::<T>())?.as_ref() as &dyn Any).downcast_ref()
    }

    /// Checks every catalog, reporting the first problem found.
    pub fn validate(&self) -> Result<(), CatalogError> {
        self.by_kind.values().try_for_each(|catalog| catalog.validate(self))
    }
}

#[cfg(test)]
mod tests;
