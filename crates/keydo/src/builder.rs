use std::any::TypeId;
use std::sync::Arc;

use ahash::AHashSet;
use keydo_core::action::ActionKind;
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
use crate::MissingPluginForActionSnafu;
use crate::MissingPluginOwner;
use crate::PluginSetupSnafu;

// TODO ADD BUILDER ERROR TYPE HERRE AND REMOVE expect calls
// Or just put it in the main error type?

/// Validate that every registered plugin action's owner plugin is loaded.
///
/// Iterates `actions.actions()` once, collecting any `ActionKind::Plugin`
/// whose owner `TypeId` is not present in `plugins`. The duplicate-type
/// guard in [`KeydoBuilder::add_plugin`] already prevents two plugins from
/// sharing a `TypeId`, so the `TypeId -> plugin index` lookup is 1:1 and a
/// missing owner is unambiguous.
///
/// Returns the full list of offending actions so the caller can surface
/// every misconfiguration in one error rather than fixing them one at a
/// time.
fn validate_plugin_action_owners(
    plugins: &[Box<dyn RunnablePlugin>],
    actions: &keydo_core::action::ActionRegistry,
) -> Result<(), Vec<MissingPluginOwner>> {
    let loaded_owners: AHashSet<TypeId> = plugins.iter().map(|p| p.type_id()).collect();

    let missing: Vec<MissingPluginOwner> = actions
        .actions()
        .filter_map(|registered| match &registered.kind {
            ActionKind::Plugin { owner, owner_name } if !loaded_owners.contains(owner) => {
                Some(MissingPluginOwner { action_id: registered.id, type_id: *owner, owner_name })
            }
            _ => None,
        })
        .collect();

    if missing.is_empty() { Ok(()) } else { Err(missing) }
}

/// Builder for the [`Keydo`] server runtime.
///
/// # Invariants
///
/// Each plugin type may be added at most once. Calling [`add_plugin`](Self::add_plugin)
/// twice with the same `P` returns [`Error::DuplicatePluginType`]. This keeps
/// the runner's `ActionId -> plugin` dispatch index unambiguous -- the
/// `TypeId -> plugin index` table built in [`ServerRunner::new`] is a 1:1 map.
///
/// Every registered `ActionKind::Plugin` action must have its owner plugin
/// loaded; [`build`](Self::build) returns
/// [`Error::MissingPluginForAction`] listing every offending action if not.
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

    /// Finalise the builder into a [`Keydo`] runtime.
    ///
    /// Validates that every registered `ActionKind::Plugin` action's owner
    /// plugin is in the loaded plugins list. If any action's owner is
    /// missing, returns [`Error::MissingPluginForAction`] with every
    /// offending action listed -- the user can fix them all in one pass.
    ///
    /// # Errors
    ///
    /// - [`Error::ActionRegistry`] if the action search index fails to build.
    /// - [`Error::MissingPluginForAction`] if any registered plugin action has no loaded owner.
    pub fn build(self) -> Result<Keydo, Error> {
        let actions = self.actions.finish()?;

        validate_plugin_action_owners(&self.plugins, &actions)
            .map_err(|missing| MissingPluginForActionSnafu { missing }.build())?;

        Ok(Keydo {
            plugins: self.plugins,
            config: self.config,
            actions: Arc::new(actions),
            keymaps: Arc::new(self.keymaps),
            logging: self.logging,
            splash_factory: self.splash_factory,
            gutters: self.gutters,
        })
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
    //! Tests for [`KeydoBuilder`] invariants.
    //!
    //! The duplicate-plugin-type guard and the build-time owner-validation
    //! both keep the runner's `TypeId -> plugin index` table unambiguous: two
    //! plugins of the same type cannot share a slot, and every registered
    //! plugin action must have a loaded owner.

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

    impl Plugin for NoopPlugin {}

    struct GhostPlugin;

    impl Plugin for GhostPlugin {}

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

    #[test]
    fn build_rejects_plugin_action_with_missing_owner() {
        // Construct a builder with NoopPlugin loaded but register an action
        // owned by GhostPlugin via `actions_mut`. The owner's plugin is
        // never added, so `build` must surface Error::MissingPluginForAction.
        let mut builder = Keydo::builder(test_config(), LoggingConfig::from_env());
        builder.add_plugin(NoopPlugin).expect("noop plugin registers");

        builder
            .actions_mut()
            .register_plugin_action::<GhostAction>(
                TypeId::of::<GhostPlugin>(),
                std::any::type_name::<GhostPlugin>(),
            )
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
        // Sanity check: a builder with one plugin and no plugin actions (or
        // only plugin actions whose owner is that plugin) builds cleanly.
        // NoopPlugin doesn't register any actions, so this exercises the
        // "no plugin actions" path of the validator.
        let builder = Keydo::builder(test_config(), LoggingConfig::from_env());
        let _ = builder.build().expect("builder with no plugin actions builds cleanly");
    }
}
