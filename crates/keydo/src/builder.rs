use std::any::TypeId;
use std::collections::HashSet;
use std::marker::PhantomData;
use std::sync::Arc;

use keydo_core::action::registry::ActionRegistryBuilder;
use keydo_core::config::GlobalConfig;
use keydo_core::keymap::KeymapRegistry;
use keydo_core::plugin::Plugin;
use keydo_core::plugin::dispatcher::MissingPluginOwner;
use keydo_core::plugin::dispatcher::PluginRegistry;
use keydo_core::plugin::registrar::PluginRegistrar;
use keydo_core::plugin::requires::Cons;
use keydo_core::plugin::requires::Nil;
use keydo_core::plugin::requires::Satisfied;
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

/// Tracks, in its type, the plugins added (`Has`) and each plugin's requirements (`Needs`), so
/// [`build`](Self::build) compiles only when every requirement was added.
///
/// # Invariants
///
/// - Each plugin type may be added at most once; a second [`add_plugin`](Self::add_plugin) with the
///   same `P` returns [`Error::DuplicatePluginType`].
/// - Every plugin's [`Plugin::Requires`] is added by the time [`build`](Self::build) is called, or
///   the call does not compile:
///
/// ```compile_fail,E0277
/// # use keydo::Keydo;
/// # use keydo_core::plugin::Plugin;
/// struct Lsp;
/// impl Plugin for Lsp {
///     type Requires = ();
/// }
/// struct Lean;
/// impl Plugin for Lean {
///     type Requires = (Lsp,);
/// }
/// # fn config() -> (keydo_core::config::GlobalConfig, keydo::LoggingConfig) { unimplemented!() }
/// # fn build() -> Result<(), keydo::Error> {
/// # let (config, logging) = config();
/// Keydo::builder(config, logging).add_plugin(Lean)?.build()?; // `Lean` requires `Lsp`, which was never added
/// # Ok(())
/// # }
/// ```
/// - Every registered `ActionKind::Plugin` action must have its owner plugin loaded by the time
///   [`build`](Self::build) runs; otherwise [`Error::MissingPluginForAction`] lists every offender.
pub struct KeydoBuilder<Has = Nil, Needs = Nil> {
    parts: Parts,
    added: PhantomData<fn() -> (Has, Needs)>,
}

struct Parts {
    plugins: Vec<Box<dyn RunnablePlugin>>,
    /// `TypeId`s we've already accepted via [`KeydoBuilder::add_plugin`].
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
        let parts = Parts {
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
        };
        Self { parts, added: PhantomData }
    }
}

impl<Has, Needs> KeydoBuilder<Has, Needs> {
    /// # Errors
    ///
    /// - [`Error::LinkedActions`] if a widget or attachment action failed to register.
    /// - [`Error::DuplicateModes`] if two modes share an id.
    /// - [`Error::ActionRegistry`] if the action search index fails to build.
    /// - [`Error::MissingPluginForAction`] if any registered plugin action has no loaded owner.
    /// - [`Error::KeymapValidation`] if a binding names an action that was never registered.
    pub fn build<Indices>(self) -> Result<Keydo, Error>
    where
        Needs: Satisfied<Has, Indices>,
    {
        let parts = self.parts;
        if let Some(source) = parts.linked {
            return Err(Error::LinkedActions { source, location: snafu::location!() });
        }
        let modes = keydo_core::mode::duplicate_modes();
        if !modes.is_empty() {
            return Err(Error::DuplicateModes { modes, location: snafu::location!() });
        }
        let actions = parts.actions.finish()?;

        actions.validate_keymaps(&parts.keymaps)?;

        let plugins = PluginRegistry::new(parts.plugins, &actions).map_err(
            |missing: Vec<MissingPluginOwner>| MissingPluginForActionSnafu { missing }.build(),
        )?;

        Ok(Keydo {
            plugins,
            config: parts.config,
            actions: Arc::new(actions),
            keymaps: Arc::new(parts.keymaps),
            logging: parts.logging,
            splash_factory: parts.splash_factory,
            gutters: parts.gutters,
            decorations: parts.decorations,
            layouts: parts.layouts,
        })
    }

    pub fn keymaps_mut(&mut self) -> &mut KeymapRegistry {
        &mut self.parts.keymaps
    }

    /// Each plugin type may be added at most once; a second call with the same `P` returns
    /// [`Error::DuplicatePluginType`].
    #[expect(clippy::type_complexity, reason = "the builder's type is what it has been given")]
    pub fn add_plugin<P: Plugin>(
        mut self,
        plugin: P,
    ) -> Result<KeydoBuilder<Cons<P, Has>, Cons<(P, P::Requires), Needs>>, Error> {
        let parts = &mut self.parts;
        let type_id = TypeId::of::<P>();
        if !parts.seen_plugin_types.insert(type_id) {
            return Err(Error::DuplicatePluginType { type_id, location: snafu::location!() });
        }

        let plugin_name = std::any::type_name::<P>();

        let registrar = PluginRegistrar::<P>::new(
            parts.config.as_ref(),
            &mut parts.actions,
            &mut parts.keymaps,
            Arc::clone(&parts.gutters),
            Arc::clone(&parts.decorations),
            Arc::clone(&parts.layouts),
        );

        let wrapper = PluginWrapper::set_up(plugin, registrar)
            .with_context(|_| PluginSetupSnafu { plugin_name })?;
        parts.plugins.push(Box::new(wrapper));
        Ok(KeydoBuilder { parts: self.parts, added: PhantomData })
    }

    pub fn set_splash_factory<F>(&mut self, factory: F) -> &mut Self
    where
        F: Fn() -> keydo_core::tui::widget::FocusEntry + Send + Sync + 'static,
    {
        self.parts.splash_factory = Some(Arc::new(factory));
        self
    }
}

#[cfg(test)]
mod tests {
    use std::any::TypeId;
    use std::sync::Arc;

    use keydo_core::action::Action;
    use keydo_core::action::PluginTarget;
    use keydo_core::config::GlobalConfig;
    use keydo_core::multiplexer::CommandTemplate;
    use keydo_core::multiplexer::MultiplexerConfig;
    use keydo_core::plugin::Plugin;
    use keydo_core::tui::widget::editor::NoopEditorMovementFactory;

    use crate::Error;
    use crate::Keydo;
    use crate::LoggingConfig;

    struct NoopPlugin;

    impl Plugin for NoopPlugin {
        type Requires = ();
    }

    struct GhostPlugin;

    impl Plugin for GhostPlugin {
        type Requires = ();
    }

    struct NeedsNoop;

    impl Plugin for NeedsNoop {
        type Requires = (NoopPlugin,);
    }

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
        GlobalConfig::new(Arc::new(NoopEditorMovementFactory), multiplexer)
    }

    #[test]
    fn a_requirement_added_after_the_plugin_that_needs_it_is_met() {
        let builder = Keydo::builder(test_config(), LoggingConfig::from_env())
            .add_plugin(NeedsNoop)
            .and_then(|builder| builder.add_plugin(NoopPlugin))
            .expect("adds");

        assert!(builder.build().is_ok());
    }

    #[test]
    fn add_plugin_rejects_duplicate_plugin_type() {
        let builder = Keydo::builder(test_config(), LoggingConfig::from_env())
            .add_plugin(NoopPlugin)
            .expect("first add_plugin succeeds");

        let Err(Error::DuplicatePluginType { type_id, .. }) = builder.add_plugin(NoopPlugin) else {
            panic!("expected Error::DuplicatePluginType for a second add_plugin of the same type");
        };

        assert_eq!(type_id, TypeId::of::<NoopPlugin>());
    }

    #[test]
    fn build_rejects_plugin_action_with_missing_owner() {
        let mut builder = Keydo::builder(test_config(), LoggingConfig::from_env())
            .add_plugin(NoopPlugin)
            .expect("noop plugin registers");

        builder
            .parts
            .actions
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
