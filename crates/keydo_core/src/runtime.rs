use std::sync::Arc;

use snafu::ResultExt;
use snafu::Snafu;

use crate::config::GlobalConfig;
use crate::config::ThemeConfig;
use crate::syntax;
use crate::syntax::SyntaxLoaderError;
use crate::syntax::config::Configuration;
use crate::theme::Theme;
use crate::theme::ThemeManager;
use crate::theme::ThemeManagerError;

#[derive(Debug, Snafu)]
#[snafu(visibility(pub))]
pub enum GlobalRuntimeError {
    #[snafu(transparent)]
    ThemeManager {
        #[snafu(source(from(ThemeManagerError, Box::new)))]
        source: Box<ThemeManagerError>,
    },

    #[snafu(transparent)]
    SyntaxLoader {
        #[snafu(source(from(SyntaxLoaderError, Box::new)))]
        source: Box<SyntaxLoaderError>,
    },

    #[snafu(display("languages.toml does not match the language schema"))]
    LanguageConfig {
        #[snafu(source(from(toml::de::Error, Box::new)))]
        source: Box<toml::de::Error>,
    },
}

pub type GlobalRuntimeResult<T> = std::result::Result<T, GlobalRuntimeError>;

pub struct GlobalRuntime {
    theme_manager: ThemeManager,
    /// Shared by every runtime [`Self::reconfigured`] makes, so grammars and queries load once.
    syntax_loader: Arc<syntax::Loader>,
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
        let syntax_loader = syntax::Loader::new(config).context(syntax::GlobsetSnafu)?;
        syntax_loader.set_scopes(theme_manager.theme().scopes().to_vec());
        Ok(Self { theme_manager, syntax_loader: Arc::new(syntax_loader) })
    }

    /// Moves the shared loader to `theme`, returning the runtime to replace this one.
    #[must_use = "the shared loader has moved to the returned runtime's theme"]
    pub fn with_theme(&self, theme: &ThemeConfig) -> GlobalRuntimeResult<Self> {
        let theme_manager = ThemeManager::new(theme)?;
        self.syntax_loader.set_scopes(theme_manager.theme().scopes().to_vec());
        Ok(Self { theme_manager, syntax_loader: Arc::clone(&self.syntax_loader) })
    }

    pub fn theme_manager(&self) -> &ThemeManager {
        &self.theme_manager
    }

    pub fn theme(&self) -> &Arc<Theme> {
        self.theme_manager.theme()
    }

    pub fn syntax_loader(&self) -> &syntax::Loader {
        &self.syntax_loader
    }
}

#[cfg(test)]
mod tests;
