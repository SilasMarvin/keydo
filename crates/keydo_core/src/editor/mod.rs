use std::any::TypeId;
use std::collections::HashSet;
use std::marker::PhantomData;
use std::sync::Arc;

use keydo_stdx::error::with_causes;
use snafu::IntoError;
use snafu::ResultExt;
use snafu::Snafu;
use typestate::Complete;
use typestate::HasPlugin;
use typestate::Listed;
use typestate::Nil;
use typestate::RunsWith;
use typestate::Tracking;
use typestate::Typed;

use crate::action::Action;
use crate::action::alias::Alias;
use crate::action::alias::AliasError;
use crate::action::registry::ActionRegistry;
use crate::action::registry::ActionRegistryBuilder;
use crate::action::registry::KeymapValidationError;
use crate::catalog::Catalog;
use crate::catalog::Catalogs;
use crate::catalog::Entry;
use crate::config::GlobalConfig;
use crate::config::ThemeConfig;
use crate::engine::SplashFactory;
use crate::keymap::KeymapLayer;
use crate::keymap::KeymapRegistry;
use crate::mode::ModeId;
use crate::plugin::Plugin;
use crate::plugin::dispatcher::MissingPluginOwner;
use crate::plugin::dispatcher::PluginRegistry;
use crate::plugin::registrar::PluginRegistrar;
use crate::plugin::wrapper::PluginWrapper;
use crate::plugin::wrapper::RunnablePlugin;
use crate::provider;
use crate::provider::Registry;
use crate::provider::RenderTables;
use crate::runtime::GlobalRuntime;
use crate::runtime::GlobalRuntimeError;
use crate::theme::Theme;
use crate::tui::widget::FocusEntry;

/// One plugin requiring another, as an [`Unchecked`] builder's `build` checks it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct PluginRequirement {
    /// The plugin that requires `required`.
    pub plugin: &'static str,
    pub required: TypeId,
    pub required_name: &'static str,
}

/// A builder that checks plugin requirements when it builds, so plugins can be added conditionally.
#[derive(Debug)]
pub struct Unchecked;

/// The builder's typestate. Its traits are `pub` so they can appear in the builder's public
/// bounds, but the module is crate-private, so code outside this crate cannot name them.
pub(crate) mod typestate {
    use std::any::TypeId;
    use std::any::type_name;
    use std::marker::PhantomData;

    use super::PluginRequirement;
    use super::Unchecked;
    use crate::action::PluginTarget;
    use crate::action::WidgetTarget;
    use crate::attachment::Attachment;
    use crate::attachment::AttachmentTarget;
    use crate::plugin::Plugin;
    use crate::plugin::requires::PluginSet;
    use crate::tui::widget::Focusable;

    /// The plugins of a [`PluginSet`], as a list and as requirements.
    pub trait Listed {
        /// The set as a list, to look a plugin up in.
        type List;

        fn requirements<By: Plugin>() -> Vec<PluginRequirement>;
    }

    /// A builder that tracks the plugins added in its type, so `build` checks requirements at
    /// compile time.
    pub struct Typed<Has, Needs>(PhantomData<fn() -> (Has, Needs)>);

    /// How a builder tracks the plugins added to it.
    pub trait Tracking {
        type Add<P: Plugin>: Tracking;
    }

    impl<Has, Needs> Tracking for Typed<Has, Needs> {
        type Add<P: Plugin> = Typed<Cons<P, Has>, Cons<(P, P::Requires), Needs>>;
    }

    impl Tracking for Unchecked {
        type Add<P: Plugin> = Unchecked;
    }

    /// `P` was added to the builder; always true of [`Unchecked`].
    pub trait HasPlugin<P, I> {}

    impl<P> HasPlugin<P, ()> for Unchecked {}

    impl<Has, Needs, P, I> HasPlugin<P, I> for Typed<Has, Needs> where Has: Contains<P, I> {}

    /// An action with this target has what runs it, given the plugins `T` tracks. A widget's or an
    /// attachment's action needs no plugin.
    pub trait RunsWith<T, I> {}

    impl<T, P: Plugin, I> RunsWith<T, I> for PluginTarget<P> where T: HasPlugin<P, I> {}

    impl<T, W: Focusable> RunsWith<T, ()> for WidgetTarget<W> {}

    impl<T, A: Attachment> RunsWith<T, ()> for AttachmentTarget<A> {}

    /// The plugins sure to be there with `P`: itself and those it requires.
    pub type Around<P> = Typed<Cons<P, <<P as Plugin>::Requires as Listed>::List>, Nil>;

    /// Every requirement the builder tracks in its type is met; always true of
    /// [`Unchecked`].
    pub trait Complete<Indices> {}

    impl Complete<()> for Unchecked {}

    impl<Has, Needs, Indices> Complete<Indices> for Typed<Has, Needs> where
        Needs: Satisfied<Has, Indices>
    {
    }

    pub struct Nil;

    pub struct Cons<H, T>(PhantomData<fn() -> (H, T)>);

    pub struct Here;

    pub struct There<I>(PhantomData<I>);

    /// `R` is in this list at position `I`; `By` is the plugin that requires it, for the error.
    #[diagnostic::on_unimplemented(
        message = "`{By}` requires `{R}`, which was never added",
        label = "add `{R}` with `add_plugin` before this",
        note = "plugins may be added in any order"
    )]
    pub trait Added<R, By, I> {}

    impl<R, By, T> Added<R, By, Here> for Cons<R, T> {}

    impl<R, By, H, T, I> Added<R, By, There<I>> for Cons<H, T> where T: Added<R, By, I> {}

    /// `P` is in this list at position `I`.
    #[diagnostic::on_unimplemented(
        message = "`{P}` was never added",
        label = "add `{P}` with `add_plugin` before this, or in a plugin, to its `Requires`"
    )]
    pub trait Contains<P, I> {}

    impl<P, T> Contains<P, Here> for Cons<P, T> {}

    impl<P, H, T, I> Contains<P, There<I>> for Cons<H, T> where T: Contains<P, I> {}

    /// Every plugin in this set is in `Has`.
    pub trait MetBy<Has, By, Is> {}

    /// Every `(plugin, requirements)` pair in this list is met by `Has`.
    pub trait Satisfied<Has, Is> {}

    impl<Has> Satisfied<Has, Nil> for Nil {}

    impl<P, S, Rest, Has, I, Is> Satisfied<Has, Cons<I, Is>> for Cons<(P, S), Rest>
    where
        S: MetBy<Has, P, I>,
        Rest: Satisfied<Has, Is>,
    {
    }

    macro_rules! plugin_list {
        () => { Nil };
        ($first:ident $(, $plugin:ident)*) => { Cons<$first, plugin_list!($($plugin),*)> };
    }

    // Implements every tuple from the full list down to `()`, peeling the first plugin each time.
    macro_rules! plugin_set {
        () => {
            plugin_set!(@impl);
        };
        (($first:ident, $first_index:ident) $(, ($plugin:ident, $index:ident))*) => {
            plugin_set!(@impl ($first, $first_index) $(, ($plugin, $index))*);
            plugin_set!($(($plugin, $index)),*);
        };
        (@impl $(($plugin:ident, $index:ident)),*) => {
            impl<$($plugin: Plugin),*> PluginSet for ($($plugin,)*) {}

            impl<$($plugin: Plugin),*> Listed for ($($plugin,)*) {
                type List = plugin_list!($($plugin),*);

                fn requirements<By: Plugin>() -> Vec<PluginRequirement> {
                    vec![$(PluginRequirement {
                        plugin: type_name::<By>(),
                        required: TypeId::of::<$plugin>(),
                        required_name: type_name::<$plugin>(),
                    }),*]
                }
            }

            impl<Has, By, $($plugin, $index),*> MetBy<Has, By, ($($index,)*)> for ($($plugin,)*)
            where
                $(Has: Added<$plugin, By, $index>,)*
            {
            }
        };
    }

    plugin_set!(
        (A, IA),
        (B, IB),
        (C, IC),
        (D, ID),
        (E, IE),
        (F, IF),
        (G, IG),
        (H, IH),
        (I, II),
        (J, IJ),
        (K, IK),
        (L, IL),
        (M, IM),
        (N, IN),
        (O, IO),
        (P, IP),
        (Q, IQ),
        (R, IR),
        (S, IS),
        (T, IT)
    );
}

/// Each requirement as a sentence, for the error that lists them.
fn unmet(missing: &[PluginRequirement]) -> String {
    let lines: Vec<_> = missing
        .iter()
        .map(|it| format!("{} requires {}, which was not added", it.plugin, it.required_name))
        .collect();
    lines.join("; ")
}

fn unowned(missing: &[MissingPluginOwner]) -> String {
    let lines: Vec<_> = missing
        .iter()
        .map(|it| {
            format!("`{}` needs {}, which was not added", it.action_id.as_str(), it.owner_name)
        })
        .collect();
    lines.join("; ")
}

fn ids(modes: &[ModeId]) -> String {
    let ids: Vec<_> = modes.iter().map(|mode| format!("`{}`", mode.as_str())).collect();
    ids.join(", ")
}

/// Why an [`EditorBuilder`] did not add a plugin or build.
#[derive(Debug, Snafu)]
#[non_exhaustive]
pub enum EditorBuilderError {
    #[snafu(display("Could not set up the plugin {plugin_name}"))]
    PluginSetup {
        #[snafu(implicit)]
        location: snafu::Location,
        #[snafu(source(from(anyhow::Error, anyhow::Error::into_boxed_dyn_error)))]
        source: Box<dyn std::error::Error + Send + Sync>,
        plugin_name: String,
    },

    #[snafu(display("Could not add {plugin_name}, which was already added"))]
    DuplicatePluginType {
        #[snafu(implicit)]
        location: snafu::Location,
        plugin_name: &'static str,
    },

    /// Surfaced by an [`Unchecked`] builder's `build`.
    #[snafu(display("{}", unmet(missing)))]
    MissingRequiredPlugins {
        #[snafu(implicit)]
        location: snafu::Location,
        missing: Vec<PluginRequirement>,
    },

    /// A registered plugin action's owner is not among the plugins added.
    #[snafu(display("{}", unowned(missing)))]
    MissingPluginForAction {
        #[snafu(implicit)]
        location: snafu::Location,
        missing: Vec<MissingPluginOwner>,
    },

    #[snafu(display("Could not register the widget and attachment actions"))]
    LinkedActions {
        #[snafu(implicit)]
        location: snafu::Location,
        #[snafu(source(from(anyhow::Error, anyhow::Error::into_boxed_dyn_error)))]
        source: Box<dyn std::error::Error + Send + Sync>,
    },

    /// A language names a formatter no plugin serves.
    #[snafu(display("No plugin serves the formatter '{formatter}' that {language} names"))]
    UnknownFormatter {
        #[snafu(implicit)]
        location: snafu::Location,
        language: String,
        formatter: String,
    },

    #[snafu(display("Mode ids registered more than once: {}", ids(modes)))]
    DuplicateModes {
        #[snafu(implicit)]
        location: snafu::Location,
        modes: Vec<ModeId>,
    },

    #[snafu(transparent)]
    KeymapValidation { source: KeymapValidationError },

    #[snafu(transparent)]
    Alias { source: AliasError },

    /// The languages, themes or another catalog are invalid, or the configured theme is not
    /// among the themes.
    #[snafu(transparent)]
    Runtime {
        #[snafu(source(from(GlobalRuntimeError, Box::new)))]
        source: Box<GlobalRuntimeError>,
    },
}

/// What an [`EditorBuilder`] assembled: the plugins and everything they registered, ready to run in
/// an [`Engine`](crate::engine::Engine).
pub struct Editor {
    pub(crate) plugins: PluginRegistry,
    pub(crate) config: Arc<GlobalConfig>,
    pub(crate) runtime: Arc<GlobalRuntime>,
    pub(crate) actions: Arc<ActionRegistry>,
    pub(crate) keymaps: Arc<KeymapRegistry>,
    pub(crate) splash_factory: Option<SplashFactory>,
    pub(crate) render: Arc<RenderTables>,
}

impl Editor {
    /// The languages, themes and other catalogs, frozen as the editor starts with them.
    pub fn runtime(&self) -> &GlobalRuntime {
        &self.runtime
    }
}

/// Assembles an editor from plugins.
///
/// Tracks, in its type, the plugins added and each one's requirements, so [`build`](Self::build)
/// compiles only when every requirement was added. [`unchecked`](Self::unchecked) trades that for a
/// check when `build` runs, for a config that adds plugins conditionally.
///
/// # Invariants
///
/// - Each plugin type may be added at most once; a second [`add_plugin`](Self::add_plugin) with the
///   same `P` returns [`EditorBuilderError::DuplicatePluginType`].
/// - Every plugin's [`Plugin::Requires`] is added by the time [`build`](Self::build) is called, or
///   the call does not compile; an [`Unchecked`] builder returns
///   [`EditorBuilderError::MissingRequiredPlugins`] instead:
///
/// ```compile_fail,E0277
/// # use keydo_core::config::GlobalConfig;
/// # use keydo_core::editor::EditorBuilderError;
/// # use keydo_core::editor::EditorBuilder;
/// # use keydo_core::plugin::Plugin;
/// struct Lsp;
/// impl Plugin for Lsp {
///     type Requires = ();
/// }
/// struct Lean;
/// impl Plugin for Lean {
///     type Requires = (Lsp,);
/// }
/// # fn config() -> GlobalConfig { unimplemented!() }
/// # fn build() -> Result<(), EditorBuilderError> {
/// EditorBuilder::new(config()).add_plugin(Lean)?.build()?; // `Lean` requires `Lsp`, which was never added
/// # Ok(())
/// # }
/// ```
/// - Every registered `ActionKind::Plugin` action must have its owner plugin loaded by the time
///   [`build`](Self::build) runs; otherwise [`EditorBuilderError::MissingPluginForAction`] lists
///   every offender.
pub struct EditorBuilder<T = Typed<Nil, Nil>> {
    parts: Parts,
    tracking: PhantomData<fn() -> T>,
}

struct Parts {
    plugins: Vec<Box<dyn RunnablePlugin>>,
    /// `TypeId`s we've already accepted via [`EditorBuilder::add_plugin`].
    /// Backs the `DuplicatePluginType` invariant in O(1) per check.
    seen_plugin_types: HashSet<TypeId>,
    /// Every added plugin's requirements, checked when `build` runs.
    requires: Vec<PluginRequirement>,
    config: Arc<GlobalConfig>,
    actions: ActionRegistryBuilder,
    /// Why the widget and attachment actions did not register, reported by `build`.
    linked: Option<anyhow::Error>,
    keymaps: KeymapRegistry,
    catalogs: Catalogs,
    splash_factory: Option<SplashFactory>,
    registry: Registry,
}

impl EditorBuilder {
    /// A builder with no plugins, starting from `config`.
    pub fn new(config: GlobalConfig) -> Self {
        let mut keymaps = KeymapRegistry::new();
        if let Err(err) = keymaps.set_leader(config.leader.clone()) {
            tracing::warn!("{}; keeping the default leader", with_causes(&err));
        }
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
            splash_factory: None,
            registry: Registry::default(),
        };
        Self { parts, tracking: PhantomData }
    }

    /// Checks plugin requirements when [`build`](Self::build) runs instead of at compile time, so
    /// plugins can be added under an `if`, or by a helper taking and returning an
    /// `EditorBuilder<Unchecked>`.
    pub fn unchecked(self) -> EditorBuilder<Unchecked> {
        EditorBuilder { parts: self.parts, tracking: PhantomData }
    }
}

impl<T: Tracking> EditorBuilder<T> {
    /// Checks what was added and freezes it into an [`Editor`] to run.
    ///
    /// # Errors
    ///
    /// - [`EditorBuilderError::LinkedActions`] if a widget or attachment action failed to register.
    /// - [`EditorBuilderError::DuplicateModes`] if two modes share an id.
    /// - [`EditorBuilderError::MissingRequiredPlugins`] if a plugin requires one that was not
    ///   added; only an [`Unchecked`] builder compiles to reach this.
    /// - [`EditorBuilderError::MissingPluginForAction`] if any registered plugin action has no
    ///   loaded owner.
    /// - [`EditorBuilderError::KeymapValidation`] if a binding names an action that was never
    ///   registered.
    /// - [`EditorBuilderError::Alias`] if an alias names an action that was never registered or
    ///   that the command palette does not list, or is itself an action's id.
    /// - [`EditorBuilderError::Runtime`] if a catalog is invalid, or has neither the configured
    ///   theme nor its fallback.
    /// - [`EditorBuilderError::UnknownFormatter`] if a language names a formatter no plugin serves.
    pub fn build<Indices>(self) -> Result<Editor, EditorBuilderError>
    where
        T: Complete<Indices>,
    {
        let mut parts = self.parts;
        if let Some(source) = parts.linked {
            return Err(LinkedActionsSnafu.into_error(source));
        }
        let modes = crate::mode::duplicate_modes();
        if !modes.is_empty() {
            return Err(EditorBuilderError::DuplicateModes { modes, location: snafu::location!() });
        }
        let missing: Vec<_> = parts
            .requires
            .iter()
            .filter(|requirement| !parts.seen_plugin_types.contains(&requirement.required))
            .copied()
            .collect();
        if !missing.is_empty() {
            let location = snafu::location!();
            return Err(EditorBuilderError::MissingRequiredPlugins { missing, location });
        }
        let actions = parts.actions.finish();

        actions.validate_keymaps(&parts.keymaps)?;
        actions.validate_aliases(parts.catalogs.catalog_mut())?;
        for chord in parts.keymaps.dangerous_chords() {
            tracing::warn!("{chord}");
        }

        let plugins = PluginRegistry::new(parts.plugins, &actions, &parts.registry).map_err(
            |missing: Vec<MissingPluginOwner>| MissingPluginForActionSnafu { missing }.build(),
        )?;

        let theme = &mut Arc::make_mut(&mut parts.config).theme;
        settle_theme(theme, &mut parts.catalogs);
        let runtime = GlobalRuntime::new(&parts.config.theme, parts.catalogs)?;
        if let Some((language, formatter)) = provider::unknown_formatter(&parts.registry, &runtime)
        {
            let location = snafu::location!();
            return Err(EditorBuilderError::UnknownFormatter { language, formatter, location });
        }

        Ok(Editor {
            plugins,
            config: parts.config,
            runtime: Arc::new(runtime),
            actions: Arc::new(actions),
            keymaps: Arc::new(parts.keymaps),
            splash_factory: parts.splash_factory,
            render: Arc::new(parts.registry.into_render()),
        })
    }

    /// The default keys of `P`, which must be added first, to remove any of them:
    /// `builder.default_keys::<GitPlugin, _>().clear_all()`.
    ///
    /// The `_` is where `P` sits among the plugins added so far, which the compiler works out to
    /// check `P` was added; an [`Unchecked`] builder takes any `P`, since its plugins are not
    /// tracked.
    pub fn default_keys<P: Plugin, I>(&mut self) -> &mut KeymapLayer
    where
        T: HasPlugin<P, I>,
    {
        self.parts.keymaps.default_keys::<P>()
    }

    /// Every keymap layer, to push the editor's own layers onto or edit a plugin's.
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
    /// # use keydo_core::action::{Action, PluginTarget};
    /// # use keydo_core::config::GlobalConfig;
    /// # use keydo_core::editor::EditorBuilder;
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
    /// # fn config() -> GlobalConfig { unimplemented!() }
    /// let mut builder = EditorBuilder::new(config());
    /// builder.alias::<ToggleBlame, _>("blame"); // `Git` was never added
    /// ```
    pub fn alias<A: Action, I>(&mut self, name: &str)
    where
        A::Target: RunsWith<T, I>,
    {
        self.catalog_mut().set(Alias::unchecked::<A>(name));
    }

    /// The themes, languages or other definitions of type `E`, to add to or edit.
    ///
    /// ```
    /// # use keydo_core::catalog::CatalogError;
    /// # use keydo_core::editor::EditorBuilder;
    /// # use keydo_core::plugin::deps::ratatui::style::Color;
    /// # use keydo_core::syntax::config::LanguageConfig;
    /// # use keydo_core::theme::{NOCTIS_BORDO, Theme};
    /// # fn edit(mut builder: EditorBuilder) -> Result<(), CatalogError> {
    /// let theme = builder.catalog_mut::<Theme>().get_mut(NOCTIS_BORDO)?;
    /// theme.set_syntax("keyword", Color::from_u32(0xf7ab72));
    /// builder.catalog_mut::<LanguageConfig>().remove("lean")?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// An edit applies at once, so make it after adding the plugins it builds on. See
    /// [`crate::catalog`].
    pub fn catalog_mut<E: Entry>(&mut self) -> &mut Catalog<E> {
        self.parts.catalogs.catalog_mut()
    }

    /// Each plugin type may be added at most once; a second call with the same `P` returns
    /// [`EditorBuilderError::DuplicatePluginType`]. A setup that registers an entry under a kind
    /// and name already taken returns [`EditorBuilderError::PluginSetup`].
    pub fn add_plugin<P: Plugin>(
        mut self,
        plugin: P,
    ) -> Result<EditorBuilder<T::Add<P>>, EditorBuilderError> {
        let parts = &mut self.parts;
        let type_id = TypeId::of::<P>();
        let plugin_name = std::any::type_name::<P>();
        if !parts.seen_plugin_types.insert(type_id) {
            return Err(EditorBuilderError::DuplicatePluginType {
                plugin_name,
                location: snafu::location!(),
            });
        }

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
        Ok(EditorBuilder { parts: self.parts, tracking: PhantomData })
    }

    /// Opens each new window on what `factory` makes instead of a scratch buffer.
    pub fn with_splash_factory<F>(mut self, factory: F) -> Self
    where
        F: Fn() -> FocusEntry + Send + Sync + 'static,
    {
        self.parts.splash_factory = Some(Arc::new(factory));
        self
    }
}

/// Replaces a theme the editor does not have with its fallback, if it has one, and logs a warning
/// that says so.
fn settle_theme(theme: &mut ThemeConfig, catalogs: &mut Catalogs) {
    let Some(fallback) = theme.fallback.take() else { return };
    let Err(err) = catalogs.catalog_mut::<Theme>().get(&theme.name) else { return };
    tracing::warn!(
        "Starting in the theme {fallback:?} instead of {:?}: {}",
        theme.name,
        with_causes(&err)
    );
    theme.name = fallback;
}

#[cfg(test)]
mod tests;
