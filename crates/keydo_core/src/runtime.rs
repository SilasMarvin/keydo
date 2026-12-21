use std::sync::Arc;

use snafu::ResultExt;
use snafu::Snafu;

use crate::config::GlobalConfig;
use crate::config::ThemeConfig;
use crate::syntax;
use crate::syntax::LanguageRegistryError;
use crate::syntax::config::Configuration;
use crate::theme::Theme;
use crate::theme::ThemeManager;
use crate::theme::ThemeManagerError;

#[derive(Debug, Snafu)]
#[snafu(visibility(pub(crate)))]
#[non_exhaustive]
pub enum GlobalRuntimeError {
    #[snafu(transparent)]
    #[non_exhaustive]
    ThemeManager {
        #[snafu(source(from(ThemeManagerError, Box::new)))]
        source: Box<ThemeManagerError>,
    },

    #[snafu(transparent)]
    #[non_exhaustive]
    Languages {
        #[snafu(source(from(LanguageRegistryError, Box::new)))]
        source: Box<LanguageRegistryError>,
    },

    #[snafu(display("languages.toml does not match the language schema"))]
    #[non_exhaustive]
    LanguageConfig {
        #[snafu(source(from(toml::de::Error, Box::new)))]
        source: Box<dyn std::error::Error + Send + Sync>,
    },
}

pub type GlobalRuntimeResult<T> = std::result::Result<T, GlobalRuntimeError>;

pub struct GlobalRuntime {
    theme_manager: ThemeManager,
    /// Shared by every runtime [`Self::reconfigured`] makes, so grammars and queries load once.
    languages: Arc<syntax::LanguageRegistry>,
}

impl GlobalRuntime {
    pub fn new(config: &GlobalConfig) -> GlobalRuntimeResult<Self> {
        let languages =
            keydo_loader::config::user_lang_config().context(syntax::UserLangConfigSnafu)?;
        Self::from_parts(ThemeManager::new(&config.theme)?, languages)
    }

    /// Keydo's own languages and the base16 theme, rather than the user's.
    pub fn built_in() -> GlobalRuntimeResult<Self> {
        Self::from_parts(ThemeManager::base16(), keydo_loader::config::default_lang_config())
    }

    fn from_parts(
        theme_manager: ThemeManager,
        languages: toml::Value,
    ) -> GlobalRuntimeResult<Self> {
        let config: Configuration = languages.try_into().context(LanguageConfigSnafu)?;
        let languages = syntax::LanguageRegistry::new(config)?;
        Ok(Self { theme_manager, languages: Arc::new(languages) })
    }

    /// This runtime with `theme` in place of its own, sharing its languages.
    #[must_use = "the theme is only in the returned runtime"]
    pub fn with_theme(&self, theme: &ThemeConfig) -> GlobalRuntimeResult<Self> {
        let theme_manager = ThemeManager::new(theme)?;
        Ok(Self { theme_manager, languages: Arc::clone(&self.languages) })
    }

    pub fn theme_manager(&self) -> &ThemeManager {
        &self.theme_manager
    }

    pub fn theme(&self) -> &Arc<Theme> {
        self.theme_manager.theme()
    }

    pub fn languages(&self) -> &syntax::LanguageRegistry {
        &self.languages
    }

    /// [`Self::built_in`] with [`syntax::LanguageRegistry::from_source_tree`]'s languages.
    #[cfg(test)]
    pub(crate) fn from_source_tree() -> Self {
        Self {
            theme_manager: ThemeManager::base16(),
            languages: Arc::new(syntax::LanguageRegistry::from_source_tree()),
        }
    }
}

#[cfg(test)]
mod tests;
