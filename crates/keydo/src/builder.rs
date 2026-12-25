use std::any::TypeId;
use std::collections::HashSet;
use std::marker::PhantomData;
use std::sync::Arc;

use keydo_core::action::Action;
use keydo_core::action::alias::Alias;
use keydo_core::action::registry::ActionRegistryBuilder;
use keydo_core::catalog::Catalog;
use keydo_core::catalog::Catalogs;
use keydo_core::catalog::Entry;
use keydo_core::config::GlobalConfig;
use keydo_core::config::ThemeConfig;
use keydo_core::keymap::KeymapLayer;
use keydo_core::keymap::KeymapRegistry;
use keydo_core::plugin::Plugin;
use keydo_core::plugin::dispatcher::MissingPluginOwner;
use keydo_core::plugin::dispatcher::PluginRegistry;
use keydo_core::plugin::registrar::PluginRegistrar;
use keydo_core::plugin::requires::Complete;
use keydo_core::plugin::requires::HasPlugin;
use keydo_core::plugin::requires::Nil;
use keydo_core::plugin::requires::PluginRequirement;
use keydo_core::plugin::requires::PluginSet;
use keydo_core::plugin::requires::RunsWith;
use keydo_core::plugin::requires::Tracking;
use keydo_core::plugin::requires::Typed;
use keydo_core::plugin::requires::Unchecked;
use keydo_core::plugin::wrapper::PluginWrapper;
use keydo_core::plugin::wrapper::RunnablePlugin;
use keydo_core::provider;
use keydo_core::provider::Registry;
use keydo_core::runtime::GlobalRuntime;
use keydo_core::theme::Theme;
use snafu::ResultExt;

use crate::Error;
use crate::Keydo;
use crate::MissingPluginForActionSnafu;
use crate::PluginSetupSnafu;

/// Tracks, in its type, the plugins added and each one's requirements, so [`build`](Self::build)
/// compiles only when every requirement was added. [`unchecked`](Self::unchecked) trades that for a
/// runtime check, for a config that adds plugins conditionally.
///
/// # Invariants
///
/// - Each plugin type may be added at most once; a second [`add_plugin`](Self::add_plugin) with the
///   same `P` returns [`Error::DuplicatePluginType`].
/// - Every plugin's [`Plugin::Requires`] is added by the time [`build`](Self::build) is called, or
///   the call does not compile; an [`Unchecked`] builder returns [`Error::MissingRequiredPlugins`]
///   instead:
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
pub struct KeydoBuilder<T = Typed<Nil, Nil>> {
    parts: Parts,
    tracking: PhantomData<fn() -> T>,
}

struct Parts {
    plugins: Vec<Box<dyn RunnablePlugin>>,
    /// `TypeId`s we've already accepted via [`KeydoBuilder::add_plugin`].
    /// Backs the `DuplicatePluginType` invariant in O(1) per check.
    seen_plugin_types: HashSet<TypeId>,
    /// Every added plugin's requirements, checked at runtime by `build`.
    requires: Vec<PluginRequirement>,
    config: Arc<GlobalConfig>,
    actions: ActionRegistryBuilder,
    /// Why the widget and attachment actions did not register, reported by `build`.
    linked: Option<anyhow::Error>,
    keymaps: KeymapRegistry,
    catalogs: Catalogs,
    logging: keydo_core::server::LoggingInfo,
    splash_factory: Option<crate::SplashFactory>,
    registry: Registry,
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
            requires: Vec::new(),
            config: Arc::new(config),
            actions,
            linked,
            keymaps,
            catalogs: Catalogs::new(),
            logging,
            splash_factory: None,
            registry: Registry::default(),
        };
        Self { parts, tracking: PhantomData }
    }

    /// Checks plugin requirements when [`build`](Self::build) runs instead of at compile time, so
    /// plugins can be added under an `if`, or by a helper taking and returning a
    /// `KeydoBuilder<Unchecked>`.
    pub fn unchecked(self) -> KeydoBuilder<Unchecked> {
        KeydoBuilder { parts: self.parts, tracking: PhantomData }
    }
}

impl<T: Tracking> KeydoBuilder<T> {
    /// # Errors
    ///
    /// - [`Error::LinkedActions`] if a widget or attachment action failed to register.
    /// - [`Error::DuplicateModes`] if two modes share an id.
    /// - [`Error::MissingRequiredPlugins`] if a plugin requires one that was not added; only an
    ///   [`Unchecked`] builder compiles to reach this.
    /// - [`Error::ActionRegistry`] if the action search index fails to build.
    /// - [`Error::MissingPluginForAction`] if any registered plugin action has no loaded owner.
    /// - [`Error::KeymapValidation`] if a binding names an action that was never registered.
    /// - [`Error::Alias`] if an alias names an action that was never registered or that the command
    ///   palette does not list, or is itself an action's id.
    /// - [`Error::Runtime`] if a catalog is invalid, or has neither the configured theme nor its
    ///   fallback.
    /// - [`Error::UnknownFormatter`] if a language names a formatter no plugin serves.
    pub fn build<Indices>(self) -> Result<Keydo, Error>
    where
        T: Complete<Indices>,
    {
        let mut parts = self.parts;
        if let Some(source) = parts.linked {
            return Err(Error::LinkedActions { source, location: snafu::location!() });
        }
        let modes = keydo_core::mode::duplicate_modes();
        if !modes.is_empty() {
            return Err(Error::DuplicateModes { modes, location: snafu::location!() });
        }
        let missing: Vec<_> = parts
            .requires
            .iter()
            .filter(|requirement| !parts.seen_plugin_types.contains(&requirement.required))
            .copied()
            .collect();
        if !missing.is_empty() {
            return Err(Error::MissingRequiredPlugins { missing, location: snafu::location!() });
        }
        let actions = parts.actions.finish()?;

        actions.validate_keymaps(&parts.keymaps)?;
        actions.validate_aliases(parts.catalogs.catalog_mut())?;

        let plugins = PluginRegistry::new(parts.plugins, &actions, &parts.registry).map_err(
            |missing: Vec<MissingPluginOwner>| MissingPluginForActionSnafu { missing }.build(),
        )?;

        settle_theme(&mut Arc::make_mut(&mut parts.config).theme, &mut parts.catalogs);
        let runtime = GlobalRuntime::new(&parts.config.theme, parts.catalogs)?;
        if let Some((language, formatter)) = provider::unknown_formatter(&parts.registry, &runtime)
        {
            let location = snafu::location!();
            return Err(Error::UnknownFormatter { language, formatter, location });
        }

        Ok(Keydo {
            plugins,
            config: parts.config,
            runtime: Arc::new(runtime),
            actions: Arc::new(actions),
            keymaps: Arc::new(parts.keymaps),
            logging: parts.logging,
            splash_factory: parts.splash_factory,
            render: Arc::new(parts.registry.into_render()),
        })
    }

    /// The default keys of `P`, which must be added first, to remove any of them:
    /// `builder.default_keys::<GitPlugin, _>().clear_all()`.
    pub fn default_keys<P: Plugin, I>(&mut self) -> &mut KeymapLayer
    where
        T: HasPlugin<P, I>,
    {
        self.parts.keymaps.default_keys::<P>()
    }

    pub fn keymaps_mut(&mut self) -> &mut KeymapRegistry {
        &mut self.parts.keymaps
    }

    /// Lets `name` stand for `A` in the command palette, in place of anything it stood for. Make it
    /// after adding the plugins, whose aliases it then replaces. To drop one of theirs, remove it
    /// from the catalog of [`Alias`].
    ///
    /// It does not compile unless the plugin that runs `A` was added:
    ///
    /// ```compile_fail,E0277
    /// # use keydo::Keydo;
    /// # use keydo_core::action::{Action, PluginTarget};
    /// # use keydo_core::plugin::Plugin;
    /// # struct Git;
    /// # impl Plugin for Git {
    /// #     type Requires = ();
    /// # }
    /// # struct ToggleBlame;
    /// # impl Action for ToggleBlame {
    /// #     const ID: &'static str = "git.toggle_blame";
    /// #     const TITLE: &'static str = "Toggle Blame";
    /// #     const DESCRIPTION: &'static str = "";
    /// #     const CATEGORY: &'static str = "Git";
    /// #     type Params = ();
    /// #     type Target = PluginTarget<Git>;
    /// # }
    /// # fn config() -> (keydo_core::config::GlobalConfig, keydo::LoggingConfig) { unimplemented!() }
    /// # let (config, logging) = config();
    /// let mut builder = Keydo::builder(config, logging);
    /// builder.alias::<ToggleBlame, _>("blame"); // `Git` was never added
    /// ```
    pub fn alias<A: Action, I>(&mut self, name: &str)
    where
        A::Target: RunsWith<T, I>,
    {
        self.catalog_mut().set(Alias::unchecked::<A>(name));
    }

    /// The themes, languages or other definitions of type `T`, to add to or edit.
    ///
    /// ```
    /// # use keydo_core::plugin::deps::ratatui::style::Color;
    /// # use keydo_core::syntax::config::LanguageConfig;
    /// # use keydo_core::theme::{NOCTIS_BORDO, Theme};
    /// # fn edit(mut builder: keydo::builder::KeydoBuilder) -> Result<(), keydo::Error> {
    /// let theme = builder.catalog_mut::<Theme>().get_mut(NOCTIS_BORDO)?;
    /// theme.set_syntax("keyword", Color::from_u32(0xf7ab72));
    /// builder.catalog_mut::<LanguageConfig>().remove("lean")?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// An edit applies at once, so make it after adding the plugins it builds on. See
    /// [`keydo_core::catalog`].
    pub fn catalog_mut<E: Entry>(&mut self) -> &mut Catalog<E> {
        self.parts.catalogs.catalog_mut()
    }

    /// Each plugin type may be added at most once; a second call with the same `P` returns
    /// [`Error::DuplicatePluginType`]. A setup that registers an entry under a kind and name
    /// already taken returns [`Error::PluginSetup`].
    pub fn add_plugin<P: Plugin>(mut self, plugin: P) -> Result<KeydoBuilder<T::Add<P>>, Error> {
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
            &mut parts.catalogs,
            &mut parts.registry,
        );

        let wrapper = PluginWrapper::set_up(plugin, registrar)
            .with_context(|_| PluginSetupSnafu { plugin_name })?;
        parts.plugins.push(Box::new(wrapper));
        parts.requires.extend(P::Requires::requirements::<P>());
        Ok(KeydoBuilder { parts: self.parts, tracking: PhantomData })
    }

    pub fn set_splash_factory<F>(mut self, factory: F) -> Self
    where
        F: Fn() -> keydo_core::tui::widget::FocusEntry + Send + Sync + 'static,
    {
        self.parts.splash_factory = Some(Arc::new(factory));
        self
    }
}

/// Replaces a theme the editor does not have with its fallback, if it has one.
fn settle_theme(theme: &mut ThemeConfig, catalogs: &mut Catalogs) {
    let Some(fallback) = theme.fallback.take() else { return };
    if let Err(err) = catalogs.catalog_mut::<Theme>().get(&theme.name) {
        tracing::warn!("Starting in the theme {fallback:?} instead of {:?}: {err}", theme.name);
        theme.name = fallback;
    }
}

#[cfg(test)]
mod tests {
    use std::any::TypeId;
    use std::sync::Arc;

    use keydo_core::action::Action;
    use keydo_core::action::PluginTarget;
    use keydo_core::action::WidgetActionOutcome;
    use keydo_core::action::WidgetTarget;
    use keydo_core::config::GlobalConfig;
    use keydo_core::config::ThemeConfig;
    use keydo_core::context::CtxMut;
    use keydo_core::context::Of;
    use keydo_core::plugin::Plugin;
    use keydo_core::register_action;
    use keydo_core::syntax::config::LanguageConfig;
    use keydo_core::test::runtime::RecordingMultiplexer;
    use keydo_core::theme::NOCTIS_BORDO;
    use keydo_core::theme::Theme;
    use keydo_core::tui::widget::editor::Editor;
    use keydo_core::tui::widget::editor::NoopEditorMovementFactory;

    use crate::Error;
    use crate::Keydo;
    use crate::LoggingConfig;
    use crate::builder::KeydoBuilder;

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

    struct NeedsBoth;

    impl Plugin for NeedsBoth {
        type Requires = (NoopPlugin, GhostPlugin);
    }

    struct Numbered<const N: usize>;

    impl<const N: usize> Plugin for Numbered<N> {
        type Requires = ();
    }

    struct NeedsTwenty;

    impl Plugin for NeedsTwenty {
        type Requires = (
            Numbered<0>,
            Numbered<1>,
            Numbered<2>,
            Numbered<3>,
            Numbered<4>,
            Numbered<5>,
            Numbered<6>,
            Numbered<7>,
            Numbered<8>,
            Numbered<9>,
            Numbered<10>,
            Numbered<11>,
            Numbered<12>,
            Numbered<13>,
            Numbered<14>,
            Numbered<15>,
            Numbered<16>,
            Numbered<17>,
            Numbered<18>,
            Numbered<19>,
        );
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
        GlobalConfig::new(
            Arc::new(NoopEditorMovementFactory),
            Arc::new(RecordingMultiplexer::default()),
        )
    }

    #[test]
    fn a_configured_theme_that_does_not_exist_does_not_build() {
        let mut config = test_config();
        config.theme = ThemeConfig::new("mine");
        let builder = Keydo::builder(config.clone(), LoggingConfig::from_env());
        assert!(matches!(builder.build(), Err(Error::Runtime { .. })));

        let mut builder = Keydo::builder(config, LoggingConfig::from_env());
        builder.catalog_mut().add(Theme::new("mine")).expect("a new name");
        assert!(builder.build().is_ok());
    }

    #[test]
    fn a_missing_theme_with_a_fallback_starts_in_the_fallback() {
        let mut config = test_config();
        config.theme = ThemeConfig::new("mine");
        config.theme.fallback = Some(NOCTIS_BORDO.to_owned());
        let builder = Keydo::builder(config.clone(), LoggingConfig::from_env());
        let keydo = builder.build().expect("falls back");
        assert_eq!(keydo.config.theme, ThemeConfig::new(NOCTIS_BORDO));
        assert_eq!(keydo.runtime.theme().name(), NOCTIS_BORDO);

        let mut builder = Keydo::builder(config, LoggingConfig::from_env());
        builder.catalog_mut().add(Theme::new("mine")).expect("a new name");
        let keydo = builder.build().expect("has the theme");
        assert_eq!(keydo.config.theme, ThemeConfig::new("mine"));
        assert_eq!(keydo.runtime.theme().name(), "mine");
    }

    #[test]
    fn a_language_naming_a_formatter_nobody_registered_does_not_build() {
        let mut builder = Keydo::builder(test_config(), LoggingConfig::from_env());
        let mut language = LanguageConfig::new("formatted");
        language.editor.format.formatter = Some("nope".into());
        builder.catalog_mut().add(language).expect("a new name");

        let Err(Error::UnknownFormatter { language, formatter, .. }) = builder.build() else {
            panic!("an unknown formatter fails the build");
        };
        assert_eq!((language.as_str(), formatter.as_str()), ("formatted", "nope"));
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
    fn every_plugin_in_a_requirement_is_checked() {
        let builder = Keydo::builder(test_config(), LoggingConfig::from_env())
            .add_plugin(GhostPlugin)
            .and_then(|builder| builder.add_plugin(NeedsBoth))
            .and_then(|builder| builder.add_plugin(NoopPlugin))
            .expect("adds");

        assert!(builder.build().is_ok());
    }

    #[test]
    fn a_plugin_can_require_twenty_plugins() {
        let builder = Keydo::builder(test_config(), LoggingConfig::from_env())
            .add_plugin(NeedsTwenty)
            .and_then(|builder| builder.add_plugin(Numbered::<0>))
            .and_then(|builder| builder.add_plugin(Numbered::<1>))
            .and_then(|builder| builder.add_plugin(Numbered::<2>))
            .and_then(|builder| builder.add_plugin(Numbered::<3>))
            .and_then(|builder| builder.add_plugin(Numbered::<4>))
            .and_then(|builder| builder.add_plugin(Numbered::<5>))
            .and_then(|builder| builder.add_plugin(Numbered::<6>))
            .and_then(|builder| builder.add_plugin(Numbered::<7>))
            .and_then(|builder| builder.add_plugin(Numbered::<8>))
            .and_then(|builder| builder.add_plugin(Numbered::<9>))
            .and_then(|builder| builder.add_plugin(Numbered::<10>))
            .and_then(|builder| builder.add_plugin(Numbered::<11>))
            .and_then(|builder| builder.add_plugin(Numbered::<12>))
            .and_then(|builder| builder.add_plugin(Numbered::<13>))
            .and_then(|builder| builder.add_plugin(Numbered::<14>))
            .and_then(|builder| builder.add_plugin(Numbered::<15>))
            .and_then(|builder| builder.add_plugin(Numbered::<16>))
            .and_then(|builder| builder.add_plugin(Numbered::<17>))
            .and_then(|builder| builder.add_plugin(Numbered::<18>))
            .and_then(|builder| builder.add_plugin(Numbered::<19>))
            .expect("adds");

        assert!(builder.build().is_ok());
    }

    #[test]
    fn an_unchecked_builder_takes_plugins_added_conditionally() {
        for add_ghost in [false, true] {
            let builder = Keydo::builder(test_config(), LoggingConfig::from_env()).unchecked();
            let builder = if std::hint::black_box(add_ghost) {
                builder.add_plugin(GhostPlugin)
            } else {
                Ok(builder)
            };
            let builder = builder.and_then(|builder| builder.add_plugin(NoopPlugin)).expect("adds");

            assert!(builder.build().is_ok(), "with the ghost plugin: {add_ghost}");
        }
    }

    #[test]
    fn an_unchecked_builder_missing_a_requirement_does_not_build() {
        let builder = Keydo::builder(test_config(), LoggingConfig::from_env())
            .unchecked()
            .add_plugin(NeedsBoth)
            .and_then(|builder| builder.add_plugin(NoopPlugin))
            .expect("adds");

        let Err(err @ Error::MissingRequiredPlugins { .. }) = builder.build() else {
            panic!("expected Error::MissingRequiredPlugins");
        };
        assert_eq!(
            err.to_string(),
            "keydo::builder::tests::NeedsBoth requires keydo::builder::tests::GhostPlugin, which \
             was not added"
        );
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
    fn default_keys_finds_the_layer_of_any_added_plugin() {
        let mut builder = Keydo::builder(test_config(), LoggingConfig::from_env())
            .add_plugin(NoopPlugin)
            .and_then(|builder| builder.add_plugin(GhostPlugin))
            .expect("both plugins register");

        builder.default_keys::<NoopPlugin, _>();
        builder.default_keys::<GhostPlugin, _>();
        assert_eq!(builder.keymaps_mut().layers().len(), 2);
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

    fn do_nothing(
        _: &mut Editor,
        _: &(),
        _: &mut CtxMut<'_, Of<Editor>>,
    ) -> anyhow::Result<WidgetActionOutcome<Editor>> {
        Ok(WidgetActionOutcome::done())
    }

    macro_rules! widget_action {
        ($action:ident, $id:literal, $searchable:literal) => {
            struct $action;

            impl Action for $action {
                const ID: &'static str = $id;
                const TITLE: &'static str = "Test";
                const DESCRIPTION: &'static str = "Does nothing.";
                const CATEGORY: &'static str = "test";
                const SEARCHABLE: bool = $searchable;
                type Params = ();
                type Target = WidgetTarget<Editor>;
            }

            register_action!($action, in *, do_nothing);
        };
    }

    widget_action!(Listed, "test.builder.listed", true);
    widget_action!(Hidden, "test.builder.hidden", false);

    /// Why a builder with `alias` in it did not build.
    fn refused(alias: impl FnOnce(&mut KeydoBuilder)) -> String {
        let mut builder = Keydo::builder(test_config(), LoggingConfig::from_env());
        alias(&mut builder);
        builder.build().err().expect("does not build").to_string()
    }

    #[test]
    fn an_alias_of_an_action_the_palette_lists_builds() {
        let mut builder = Keydo::builder(test_config(), LoggingConfig::from_env());
        builder.alias::<Listed, _>("l!");
        assert!(builder.build().is_ok());
    }

    #[test]
    fn an_alias_that_could_not_run_its_action_does_not_build() {
        assert_eq!(
            refused(|builder| builder.alias::<Hidden, _>("h")),
            "The alias 'h' runs test.builder.hidden, which the command palette does not list"
        );
        assert_eq!(
            refused(|builder| builder.alias::<Listed, _>("test.builder.hidden")),
            "The alias 'test.builder.hidden' for test.builder.listed is already an action's id"
        );
        for name in ["", "two words"] {
            let error = refused(|builder| builder.alias::<Listed, _>(name));
            assert!(error.contains("is not one word"), "{error}");
        }
    }

    #[test]
    fn an_unchecked_builder_missing_an_aliased_actions_plugin_does_not_build() {
        let mut builder = Keydo::builder(test_config(), LoggingConfig::from_env()).unchecked();
        builder.alias::<GhostAction, _>("g");
        assert_eq!(
            builder.build().err().expect("does not build").to_string(),
            "The alias 'g' runs test.builder.ghost_action, which no added plugin provides"
        );
    }
}
