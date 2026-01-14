use std::sync::Arc;

use snafu::Snafu;

use crate::settings::GlobalSettings;
use crate::syntax;
use crate::syntax::SyntaxLoaderError;
use crate::theme::Theme;
use crate::theme::ThemeManager;
use crate::theme::ThemeManagerError;

#[derive(Debug, Snafu)]
#[snafu(visibility(pub))]
pub enum GlobalRuntimeError {
    #[snafu(transparent)]
    ThemeManager { source: ThemeManagerError },

    #[snafu(transparent)]
    SyntaxLoader { source: SyntaxLoaderError },
}

pub type GlobalRuntimeResult<T> = std::result::Result<T, GlobalRuntimeError>;

pub struct GlobalRuntime {
    theme_manager: ThemeManager,
    syntax_loader: syntax::Loader,
}

impl GlobalRuntime {
    pub fn new(settings: &GlobalSettings) -> GlobalRuntimeResult<Self> {
        let theme_manager = ThemeManager::new(settings)?;
        let mut syntax_loader = syntax::load_loader(crate::paths::languages_path())?;
        syntax_loader.set_scopes(theme_manager.theme().scopes().to_vec());
        Ok(Self { theme_manager, syntax_loader })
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
