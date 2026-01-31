use std::sync::Arc;

use keydo_core::action::ActionRegistryBuilder;
use keydo_core::config::GlobalConfig;
use keydo_core::keymap::KeymapRegistry;
use keydo_core::plugin::Plugin;
use keydo_core::plugin::PluginRegistrar;
use keydo_core::plugin::PluginWrapper;
use keydo_core::plugin::RunnablePlugin;
use keydo_core::tui::widget::document::gutter::GlobalGutterRegistry;
use snafu::ResultExt;

use crate::Error;
use crate::Keydo;
use crate::PluginSetupSnafu;

// TODO ADD BUILDER ERROR TYPE HERRE AND REMOVE expect calls
// Or just put it in the main error type?

pub struct KeydoBuilder {
    plugins: Vec<Box<dyn RunnablePlugin>>,
    config: Arc<GlobalConfig>,
    actions: ActionRegistryBuilder,
    keymaps: KeymapRegistry,
    logging: keydo_core::server::LoggingInfo,
    splash_factory: crate::SplashFactory,
    gutters: Arc<GlobalGutterRegistry>,
}

impl KeydoBuilder {
    pub fn new(config: GlobalConfig, logging: crate::LoggingConfig) -> Self {
        let logging = logging.install();
        let mut keymaps = KeymapRegistry::new();
        keymaps.set_leader(config.leader.clone());
        let splash_builder = keydo_core::tui::widget::splash::SplashBuilder::new();
        let splash_factory = std::sync::Arc::new(move || splash_builder.build_entry());
        Self {
            plugins: Vec::new(),
            config: Arc::new(config),
            actions: ActionRegistryBuilder::new(),
            keymaps,
            logging,
            splash_factory,
            gutters: Arc::new(GlobalGutterRegistry::new()),
        }
    }

    pub fn build(self) -> Keydo {
        let actions = self.actions.finish().expect("failed to build action search index");

        Keydo {
            plugins: self.plugins,
            config: self.config,
            actions: Arc::new(actions),
            keymaps: Arc::new(self.keymaps),
            logging: self.logging,
            splash_factory: self.splash_factory,
            gutters: self.gutters,
        }
    }

    pub fn actions_mut(&mut self) -> &mut ActionRegistryBuilder {
        &mut self.actions
    }

    pub fn keymaps_mut(&mut self) -> &mut KeymapRegistry {
        &mut self.keymaps
    }

    pub fn add_plugin<P: Plugin>(&mut self, mut plugin: P) -> Result<&mut Self, Error> {
        // Ensure inventory-driven widget actions are registered once before any plugins configure
        // keymaps.
        self.actions
            .register_inventory_widget_actions()
            .expect("failed to register inventory widget actions");

        let plugin_name = std::any::type_name::<P>();

        // 1. Create a registrar for this specific plugin type
        let mut registrar = PluginRegistrar::<P>::new(
            self.config.as_ref(),
            &mut self.actions,
            &mut self.keymaps,
            Arc::clone(&self.gutters),
        );

        // 1a. Register plugin actions collected via inventory before plugin setup so keymaps can
        // bind them.
        registrar
            .register_inventory_actions()
            .with_context(|_| PluginSetupSnafu { plugin_name })?;

        // 2. Let the plugin register its hooks
        plugin.setup(&mut registrar).with_context(|_| PluginSetupSnafu { plugin_name })?;

        // 3. Wrap the plugin + listeners together
        let wrapper = PluginWrapper {
            instance: plugin,
            listeners: registrar.listeners,
            action_handlers: registrar.action_handlers,
        };

        // 4. Store type-erased version
        self.plugins.push(Box::new(wrapper));
        Ok(self)
    }

    pub fn set_splash_factory<F>(&mut self, factory: F) -> &mut Self
    where
        F: Fn() -> keydo_core::tui::widget::FocusEntry + Send + Sync + 'static,
    {
        self.splash_factory = Arc::new(factory);
        self
    }
}
