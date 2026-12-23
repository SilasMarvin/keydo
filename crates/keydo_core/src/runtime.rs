use std::sync::Arc;

use snafu::Snafu;

use crate::catalog::Catalog;
use crate::catalog::CatalogError;
use crate::catalog::Catalogs;
use crate::catalog::Entry;
use crate::config::ThemeConfig;
use crate::formatting::Formatters;
use crate::formatting::FormattersError;
use crate::formatting::plumbing::FormatterRegistry;
use crate::syntax::LanguageRegistry;
use crate::syntax::LanguageRegistryError;
use crate::syntax::config::LanguageConfig;
use crate::theme::TERMINAL;
use crate::theme::Theme;

#[derive(Debug, Snafu)]
#[snafu(visibility(pub(crate)))]
#[non_exhaustive]
pub enum GlobalRuntimeError {
    #[snafu(transparent)]
    #[non_exhaustive]
    Catalog { source: CatalogError },

    #[snafu(transparent)]
    #[non_exhaustive]
    Languages {
        #[snafu(source(from(LanguageRegistryError, Box::new)))]
        source: Box<LanguageRegistryError>,
    },
}

pub type GlobalRuntimeResult<T> = std::result::Result<T, GlobalRuntimeError>;

pub struct GlobalRuntime {
    theme: Arc<Theme>,
    /// Shared by every runtime [`Self::with_theme`] makes, so grammars and queries load once.
    languages: Arc<LanguageRegistry>,
    catalogs: Arc<Catalogs>,
    formatters: Arc<Formatters>,
}

impl GlobalRuntime {
    /// Validates `catalogs` and freezes them, drawing in the one of their themes `theme` names.
    pub fn new(theme: &ThemeConfig, catalogs: Catalogs) -> GlobalRuntimeResult<Self> {
        catalogs.validate()?;
        let languages = catalogs.catalog::<LanguageConfig>().into_iter().flat_map(Catalog::iter);
        let languages = LanguageRegistry::new(languages.cloned())?;
        Ok(Self {
            theme: named(&catalogs, theme)?,
            languages: Arc::new(languages),
            catalogs: Arc::new(catalogs),
            formatters: Arc::default(),
        })
    }

    /// Keydo's own languages and the terminal theme, rather than the user's.
    pub fn built_in() -> GlobalRuntimeResult<Self> {
        Self::new(&ThemeConfig::new(TERMINAL), Catalogs::new())
    }

    /// This runtime with `theme` in place of its own, sharing its languages.
    #[must_use = "the theme is only in the returned runtime"]
    pub fn with_theme(&self, theme: &ThemeConfig) -> GlobalRuntimeResult<Self> {
        Ok(Self {
            theme: named(&self.catalogs, theme)?,
            languages: Arc::clone(&self.languages),
            catalogs: Arc::clone(&self.catalogs),
            formatters: Arc::clone(&self.formatters),
        })
    }

    /// This runtime with each language's formatters, as the plugins registered them and the
    /// languages list them.
    ///
    /// # Errors
    ///
    /// A language names a formatter no plugin registers, or two plugins register one name.
    #[doc(hidden)]
    pub fn with_formatters(self, registry: &FormatterRegistry) -> Result<Self, FormattersError> {
        let formatters = registry.resolve(self.catalog())?;
        Ok(Self { formatters: Arc::new(formatters), ..self })
    }

    /// Each language's formatters, in the order to try them.
    pub(crate) fn formatters(&self) -> &Formatters {
        &self.formatters
    }

    pub fn theme(&self) -> &Arc<Theme> {
        &self.theme
    }

    pub fn languages(&self) -> &LanguageRegistry {
        &self.languages
    }

    /// Every `T` this editor was built with, or `None` when nothing in it called for the kind.
    pub fn catalog<T: Entry>(&self) -> Option<&Catalog<T>> {
        self.catalogs.catalog()
    }
}

fn named(catalogs: &Catalogs, theme: &ThemeConfig) -> Result<Arc<Theme>, CatalogError> {
    let themes = catalogs.catalog::<Theme>().expect("every `Catalogs` holds the themes");
    themes.get(&theme.name).map(|theme| Arc::new(theme.clone()))
}

#[cfg(test)]
mod tests;
