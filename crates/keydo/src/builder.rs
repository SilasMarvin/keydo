use std::any::TypeId;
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

/// Builder for the [`Keydo`] server runtime.
///
/// # Invariants
///
/// Each plugin type may be added at most once. Calling [`add_plugin`](Self::add_plugin)
/// twice with the same `P` returns [`Error::DuplicatePluginType`]. This keeps
/// the runner's `ActionId -> plugin` dispatch index unambiguous -- the
/// `TypeId -> plugin index` table built in [`ServerRunner::new`] is a 1:1 map.
pub struct KeydoBuilder {
    plugins: Vec<Box<dyn RunnablePlugin>>,
    config: Arc<GlobalConfig>,
    actions: ActionRegistryBuilder,
    keymaps: KeymapRegistry,
    logging: keydo_core::server::LoggingInfo,
    splash_factory: Option<crate::SplashFactory>,
    gutters: Arc<GlobalGutterRegistry>,
}

impl KeydoBuilder {
    pub fn new(config: GlobalConfig, logging: crate::LoggingConfig) -> Self {
        let logging = logging.install();
        let mut keymaps = KeymapRegistry::new();
        keymaps.set_leader(config.leader.clone());
        Self {
            plugins: Vec::new(),
            config: Arc::new(config),
            actions: ActionRegistryBuilder::new(),
            keymaps,
            logging,
            splash_factory: None,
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

    /// Register a plugin with the runtime.
    ///
    /// Each plugin type may be added at most once -- a second call with the
    /// same `P` returns [`Error::DuplicatePluginType`]. This keeps the
    /// runner's dispatch index unambiguous.
    pub fn add_plugin<P: Plugin>(&mut self, mut plugin: P) -> Result<&mut Self, Error> {
        let type_id = TypeId::of::<P>();
        if self.plugins.iter().any(|p| p.type_id() == type_id) {
            return Err(Error::DuplicatePluginType { type_id, location: snafu::location!() });
        }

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

        // 4. Store the type-erased wrapper. The runner will discover the plugin's `TypeId` via
        //    `RunnablePlugin::type_id()` when it builds the dispatch table -- nothing parallel to
        //    maintain here.
        self.plugins.push(Box::new(wrapper));
        Ok(self)
    }

    pub fn set_splash_factory<F>(&mut self, factory: F) -> &mut Self
    where
        F: Fn() -> keydo_core::tui::widget::FocusEntry + Send + Sync + 'static,
    {
        self.splash_factory = Some(Arc::new(factory));
        self
    }
}

#[cfg(test)]
mod tests {
    //! Tests for [`KeydoBuilder::add_plugin`] invariants.
    //!
    //! The duplicate-plugin-type guard keeps the runner's
    //! `TypeId -> plugin index` table unambiguous: two plugins of the same
    //! type cannot share a slot, so the mapping is 1:1.

    use std::sync::Arc;

    use keydo_core::config::EditorConfig;
    use keydo_core::config::GlobalConfig;
    use keydo_core::config::ThemeConfig;
    use keydo_core::keymap::default_leader_sequence;
    use keydo_core::multiplexer::CommandTemplate;
    use keydo_core::multiplexer::MultiplexerConfig;
    use keydo_core::plugin::Plugin;

    use crate::Error;
    use crate::Keydo;
    use crate::LoggingConfig;

    struct NoopPlugin;

    impl Plugin for NoopPlugin {}

    fn test_config() -> GlobalConfig {
        let multiplexer = MultiplexerConfig::new(
            CommandTemplate { program: "true", args: &["{script}"] },
            CommandTemplate { program: "true", args: &["{script}"] },
        )
        .expect("multiplexer config");
        GlobalConfig {
            editor_movement: Arc::new(keydo_core::tui::widget::editor::NoopEditorMovementFactory),
            editor: EditorConfig::default(),
            leader: default_leader_sequence(),
            multiplexer,
            theme: ThemeConfig::default(),
        }
    }

    #[test]
    fn add_plugin_rejects_duplicate_plugin_type() {
        let mut builder = Keydo::builder(test_config(), LoggingConfig::from_env());
        builder.add_plugin(NoopPlugin).expect("first add_plugin succeeds");

        // Second add_plugin with the same type must surface as
        // Error::DuplicatePluginType so the dispatch index stays unambiguous.
        let Err(Error::DuplicatePluginType { type_id, .. }) = builder.add_plugin(NoopPlugin) else {
            panic!("expected Error::DuplicatePluginType for a second add_plugin of the same type");
        };
        // We don't assert anything about the type_id value (it's a TypeId
        // printed as an opaque address); we just confirm the error variant
        // arrived with a populated location and type_id.
        let _ = type_id;

        // The first plugin must still be present: a failed second add_plugin
        // must not partially mutate the builder state.
        assert_eq!(
            builder.plugins.len(),
            1,
            "first plugin should remain after a rejected duplicate",
        );
    }
}
