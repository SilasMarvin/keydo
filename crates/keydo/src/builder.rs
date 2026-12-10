use std::any::TypeId;
use std::collections::HashSet;
use std::sync::Arc;

use keydo_core::action::registry::ActionRegistryBuilder;
use keydo_core::config::GlobalConfig;
use keydo_core::keymap::KeymapRegistry;
use keydo_core::plugin::Plugin;
use keydo_core::plugin::dispatcher::MissingPluginOwner;
use keydo_core::plugin::dispatcher::PluginRegistry;
use keydo_core::plugin::registrar::PluginRegistrar;
use keydo_core::plugin::wrapper::PluginWrapper;
use keydo_core::plugin::wrapper::RunnablePlugin;
use keydo_core::tui::widget::document::decoration::GlobalDecorationRegistry;
use keydo_core::tui::widget::document::gutter::GlobalGutterRegistry;
use keydo_core::tui::widget::document::layout::GlobalLayoutRegistry;
use snafu::ResultExt;

use crate::Error;
use crate::Keydo;
use crate::MissingPluginForActionSnafu;
use crate::PluginSetupSnafu;

/// # Invariants
///
/// - Each plugin type may be added at most once; a second [`add_plugin`](Self::add_plugin) with the
///   same `P` returns [`Error::DuplicatePluginType`].
/// - Every registered `ActionKind::Plugin` action must have its owner plugin loaded by the time
///   [`build`](Self::build) runs; otherwise [`Error::MissingPluginForAction`] lists every offender.
pub struct KeydoBuilder {
    plugins: Vec<Box<dyn RunnablePlugin>>,
    /// `TypeId`s we've already accepted via [`add_plugin`](Self::add_plugin).
    /// Backs the `DuplicatePluginType` invariant in O(1) per check.
    seen_plugin_types: HashSet<TypeId>,
    config: Arc<GlobalConfig>,
    actions: ActionRegistryBuilder,
    /// Why the widget and attachment actions did not register, reported by `build`.
    linked: Option<anyhow::Error>,
    keymaps: KeymapRegistry,
    logging: keydo_core::server::LoggingInfo,
    splash_factory: Option<crate::SplashFactory>,
    gutters: Arc<GlobalGutterRegistry>,
    decorations: Arc<GlobalDecorationRegistry>,
    layouts: Arc<GlobalLayoutRegistry>,
}

impl KeydoBuilder {
    pub fn new(config: GlobalConfig, logging: crate::LoggingConfig) -> Self {
        let logging = logging.install();
        let mut keymaps = KeymapRegistry::new();
        keymaps.set_leader(config.leader.clone());
        let mut actions = ActionRegistryBuilder::new();
        let linked = actions.register_linked().err();
        Self {
            plugins: Vec::new(),
            seen_plugin_types: HashSet::new(),
            config: Arc::new(config),
            actions,
            linked,
            keymaps,
            logging,
            splash_factory: None,
            gutters: Arc::new(GlobalGutterRegistry::new()),
            decorations: Arc::new(GlobalDecorationRegistry::new()),
            layouts: Arc::new(GlobalLayoutRegistry::new()),
        }
    }

    /// # Errors
    ///
    /// - [`Error::LinkedActions`] if a widget or attachment action failed to register.
    /// - [`Error::DuplicateModes`] if two modes share an id.
    /// - [`Error::ActionRegistry`] if the action search index fails to build.
    /// - [`Error::MissingPluginForAction`] if any registered plugin action has no loaded owner.
    /// - [`Error::KeymapValidation`] if a binding names an action that was never registered.
    pub fn build(self) -> Result<Keydo, Error> {
        if let Some(source) = self.linked {
            return Err(Error::LinkedActions { source, location: snafu::location!() });
        }
        let modes = keydo_core::mode::duplicate_modes();
        if !modes.is_empty() {
            return Err(Error::DuplicateModes { modes, location: snafu::location!() });
        }
        let actions = self.actions.finish()?;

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
            layouts: self.layouts,
        })
    }

    pub fn keymaps_mut(&mut self) -> &mut KeymapRegistry {
        &mut self.keymaps
    }

    /// Each plugin type may be added at most once; a second call with the same `P` returns
    /// [`Error::DuplicatePluginType`].
    pub fn add_plugin<P: Plugin>(&mut self, plugin: P) -> Result<&mut Self, Error> {
        let type_id = TypeId::of::<P>();
        if !self.seen_plugin_types.insert(type_id) {
            return Err(Error::DuplicatePluginType { type_id, location: snafu::location!() });
        }

        let plugin_name = std::any::type_name::<P>();

        let registrar = PluginRegistrar::<P>::new(
            self.config.as_ref(),
            &mut self.actions,
            &mut self.keymaps,
            Arc::clone(&self.gutters),
            Arc::clone(&self.decorations),
            Arc::clone(&self.layouts),
        );

        let wrapper = PluginWrapper::set_up(plugin, registrar)
            .with_context(|_| PluginSetupSnafu { plugin_name })?;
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
    use std::any::TypeId;
    use std::sync::Arc;

    use keydo_core::action::Action;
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

    impl Action for GhostAction {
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

        let Err(Error::DuplicatePluginType { type_id, .. }) = builder.add_plugin(NoopPlugin) else {
            panic!("expected Error::DuplicatePluginType for a second add_plugin of the same type");
        };

        assert_eq!(type_id, TypeId::of::<NoopPlugin>());
    }

    #[test]
    fn build_rejects_plugin_action_with_missing_owner() {
        let mut builder = Keydo::builder(test_config(), LoggingConfig::from_env());
        builder.add_plugin(NoopPlugin).expect("noop plugin registers");

        builder.actions.register_plugin_action::<GhostAction>().expect("ghost action registers");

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
