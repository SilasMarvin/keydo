use std::any::TypeId;
use std::collections::HashSet;
use std::marker::PhantomData;
use std::sync::Arc;

use keydo_core::action::ActionRegistryBuilder;
use keydo_core::config::GlobalConfig;
use keydo_core::keymap::KeymapRegistry;
use keydo_core::plugin::MissingPluginOwner;
use keydo_core::plugin::Plugin;
use keydo_core::plugin::PluginRegistrar;
use keydo_core::plugin::PluginRegistry;
use keydo_core::plugin::PluginWrapper;
use keydo_core::plugin::RunnablePlugin;
use keydo_core::plugin::requires::And;
use keydo_core::plugin::requires::Nothing;
use keydo_core::plugin::requires::Satisfied;
use keydo_core::tui::widget::document::decoration::GlobalDecorationRegistry;
use keydo_core::tui::widget::document::gutter::GlobalGutterRegistry;
use snafu::ResultExt;

use crate::Error;
use crate::Keydo;
use crate::MissingPluginForActionSnafu;
use crate::PluginSetupSnafu;

/// # Invariants
///
/// - Each plugin type may be added at most once; a second [`add_plugin`](Self::add_plugin) with the
///   same `P` returns [`Error::DuplicatePluginType`].
/// - Every plugin's [`Plugin::Requires`] must also have been added, or [`build`](Self::build) does
///   not compile. See [`keydo_core::plugin::requires`].
/// - Every registered `ActionKind::Plugin` action must have its owner plugin loaded by the time
///   [`build`](Self::build) runs; otherwise [`Error::MissingPluginForAction`] lists every offender.
pub struct KeydoBuilder<L = Nothing> {
    plugins: Vec<Box<dyn RunnablePlugin>>,
    /// `TypeId`s we've already accepted via [`add_plugin`](Self::add_plugin).
    /// Backs the `DuplicatePluginType` invariant in O(1) per check.
    seen_plugin_types: HashSet<TypeId>,
    config: Arc<GlobalConfig>,
    actions: ActionRegistryBuilder,
    keymaps: KeymapRegistry,
    logging: keydo_core::server::LoggingInfo,
    splash_factory: Option<crate::SplashFactory>,
    gutters: Arc<GlobalGutterRegistry>,
    decorations: Arc<GlobalDecorationRegistry>,
    /// The plugins added so far.
    loaded: PhantomData<L>,
}

impl KeydoBuilder<Nothing> {
    pub fn new(config: GlobalConfig, logging: crate::LoggingConfig) -> Self {
        let logging = logging.install();
        let mut keymaps = KeymapRegistry::new();
        keymaps.set_leader(config.leader.clone());
        Self {
            plugins: Vec::new(),
            seen_plugin_types: HashSet::new(),
            config: Arc::new(config),
            actions: ActionRegistryBuilder::new(),
            keymaps,
            logging,
            splash_factory: None,
            gutters: Arc::new(GlobalGutterRegistry::new()),
            decorations: Arc::new(GlobalDecorationRegistry::new()),
            loaded: PhantomData,
        }
    }
}

impl<L> KeydoBuilder<L> {
    /// # Errors
    ///
    /// - [`Error::ActionRegistry`] if the action search index fails to build.
    /// - [`Error::MissingPluginForAction`] if any registered plugin action has no loaded owner.
    /// - [`Error::KeymapValidation`] if a binding names an action that was never registered, which
    ///   is what a keymap referring to a plugin the config did not load looks like.
    pub fn build<I>(self) -> Result<Keydo, Error>
    where
        L: Satisfied<L, I>,
    {
        let actions = self.actions.finish()?;

        // Here rather than at startup. A binding naming an action nothing registered is a
        // mistake in how the editor was assembled, and the assembly is right here — deferring
        // it to `run` means a config can be built in a test, pass, and still refuse to start.
        actions.validate_keymaps(&self.keymaps)?;

        let plugins = PluginRegistry::new(self.plugins, &actions).map_err(
            |missing: Vec<MissingPluginOwner>| MissingPluginForActionSnafu { missing }.build(),
        )?;

        Ok(Keydo {
            plugins,
            config: self.config,
            actions: Arc::new(actions),
            keymaps: Arc::new(self.keymaps),
            logging: self.logging,
            splash_factory: self.splash_factory,
            gutters: self.gutters,
            decorations: self.decorations,
        })
    }

    pub fn actions_mut(&mut self) -> &mut ActionRegistryBuilder {
        &mut self.actions
    }

    pub fn keymaps_mut(&mut self) -> &mut KeymapRegistry {
        &mut self.keymaps
    }

    /// Adds a plugin, and says so in the returned builder's type.
    ///
    /// Each plugin type may be added at most once; a second call with the same `P` returns
    /// [`Error::DuplicatePluginType`].
    pub fn add_plugin<P: Plugin>(
        mut self,
        mut plugin: P,
    ) -> Result<KeydoBuilder<And<P, L>>, Error> {
        let type_id = TypeId::of::<P>();
        if !self.seen_plugin_types.insert(type_id) {
            return Err(Error::DuplicatePluginType { type_id, location: snafu::location!() });
        }

        // Ensure inventory-driven widget actions are registered once before any plugins configure
        // keymaps.
        self.actions
            .register_inventory_widget_actions()
            // TODO: Make this return a result -- why do we have registration functions that return
            // different result types
            .expect("failed to register inventory widget actions");

        let plugin_name = std::any::type_name::<P>();

        // 1. Create a registrar for this specific plugin type
        let mut registrar = PluginRegistrar::<P>::new(
            self.config.as_ref(),
            &mut self.actions,
            &mut self.keymaps,
            Arc::clone(&self.gutters),
            Arc::clone(&self.decorations),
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
            window_listeners: registrar.window_listeners,
            action_handlers: registrar.action_handlers,
        };

        // 4. Store the type-erased wrapper.
        self.plugins.push(Box::new(wrapper));

        // Everything moves across unchanged; only the type says something new.
        Ok(KeydoBuilder {
            plugins: self.plugins,
            seen_plugin_types: self.seen_plugin_types,
            config: self.config,
            actions: self.actions,
            keymaps: self.keymaps,
            logging: self.logging,
            splash_factory: self.splash_factory,
            gutters: self.gutters,
            decorations: self.decorations,
            loaded: PhantomData,
        })
    }

    pub fn set_splash_factory<F>(mut self, factory: F) -> Self
    where
        F: Fn() -> keydo_core::tui::widget::FocusEntry + Send + Sync + 'static,
    {
        self.splash_factory = Some(Arc::new(factory));
        self
    }
}

#[cfg(test)]
mod tests {
    use std::any::TypeId;
    use std::sync::Arc;

    use keydo_core::action::KeydoAction;
    use keydo_core::action::PluginTarget;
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

    impl Plugin for NoopPlugin {
        type Requires = keydo_core::requires![];
    }

    struct GhostPlugin;

    impl Plugin for GhostPlugin {
        type Requires = keydo_core::requires![];
    }

    struct GhostAction;

    impl KeydoAction for GhostAction {
        const ID: &'static str = "test.builder.ghost_action";
        const TITLE: &'static str = "Ghost Plugin Action";
        const DESCRIPTION: &'static str = "Owned by GhostPlugin, which is never added.";
        const CATEGORY: &'static str = "test";
        type Params = ();
        type Target = PluginTarget<GhostPlugin>;
    }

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
        let builder = Keydo::builder(test_config(), LoggingConfig::from_env());
        let builder = builder.add_plugin(NoopPlugin).expect("first add_plugin succeeds");

        let Err(Error::DuplicatePluginType { type_id, .. }) = builder.add_plugin(NoopPlugin) else {
            panic!("expected Error::DuplicatePluginType for a second add_plugin of the same type");
        };

        assert_eq!(type_id, TypeId::of::<NoopPlugin>());
    }

    #[test]
    fn build_rejects_plugin_action_with_missing_owner() {
        let builder = Keydo::builder(test_config(), LoggingConfig::from_env());
        let mut builder = builder.add_plugin(NoopPlugin).expect("noop plugin registers");

        builder
            .actions_mut()
            .register_plugin_action::<GhostAction>()
            .expect("ghost action registers");

        let Err(Error::MissingPluginForAction { missing, .. }) = builder.build() else {
            panic!(
                "expected Error::MissingPluginForAction for an action whose owner plugin is not loaded"
            );
        };

        assert_eq!(missing.len(), 1, "exactly one offending action");
        assert_eq!(
            missing[0].action_id,
            keydo_core::action::ActionId::new("test.builder.ghost_action")
        );
        assert_eq!(missing[0].type_id, TypeId::of::<GhostPlugin>());
        assert!(
            missing[0].owner_name.contains("GhostPlugin"),
            "owner_name should include the missing owner's type name, got {:?}",
            missing[0].owner_name,
        );
    }

    #[test]
    fn build_succeeds_when_all_plugin_actions_have_loaded_owners() {
        let builder = Keydo::builder(test_config(), LoggingConfig::from_env());
        let _ = builder.build().expect("builder with no plugin actions builds cleanly");
    }
}
