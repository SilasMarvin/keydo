use std::sync::Arc;

use keydo_core::settings::GlobalSettings;
use keydo_core::theme::Theme;

pub struct ThemeManager {
    theme: Arc<Theme>,
}

impl ThemeManager {
    pub fn new(settings: &GlobalSettings) -> anyhow::Result<Self> {
        let loader = keydo_core::theme::Loader::new(&settings.theme.search_dirs);
        let name = settings.theme.name.clone();
        let (theme, warnings) = match loader.load_with_warnings(&name) {
            Ok((theme, warnings)) => (theme, warnings),
            Err(err) => {
                let search_dirs = settings
                    .theme
                    .search_dirs
                    .iter()
                    .map(|dir| dir.display().to_string())
                    .collect::<Vec<_>>()
                    .join(", ");
                tracing::error!(
                    "Failed to load theme '{name}' (search dirs: [{search_dirs}]): {err}. Falling back to default theme.",
                );
                (loader.default(), Vec::new())
            }
        };

        for warning in warnings {
            tracing::warn!("Theme '{}': {}", name, warning);
        }

        Ok(Self { theme: Arc::new(theme) })
    }

    pub fn theme(&self) -> &Arc<Theme> {
        &self.theme
    }
}
