//! The plugin registrar: every plugin is given a `PluginRegistrar<'_, P>` for
//! the duration of its `setup` callback. The registrar owns the typed maps of
//! listeners, action handlers and request handlers; the engine consumes the type-erased version
//! in `PluginWrapper<P>` (see `super::wrapper`).

use std::any::Any;
use std::any::TypeId;
use std::any::type_name;
use std::marker::PhantomData;

use ahash::HashMap;
use snafu::location;

use crate::action::Action;
use crate::action::ActionId;
use crate::action::alias::Alias;
use crate::action::registry::ActionRegistryBuilder;
use crate::catalog::Catalog;
use crate::catalog::Catalogs;
use crate::catalog::Entry;
use crate::config::GlobalConfig;
use crate::context::CtxMut;
use crate::context::EventCtx;
use crate::context::Global;
use crate::context::InWindow;
use crate::context::scope::EventSealed;
use crate::editor::typestate::Around;
use crate::editor::typestate::RunsWith;
use crate::event::Event;
use crate::format::Formatter;
use crate::keymap::KeymapLayer;
use crate::keymap::KeymapRegistry;
use crate::plugin::ActionHandlerFn;
use crate::plugin::DuplicateNameSnafu;
use crate::plugin::EventListenerFn;
use crate::plugin::InvalidNameSnafu;
use crate::plugin::Plugin;
use crate::plugin::PluginDispatchError;
use crate::plugin::RequestFn;
use crate::provider::Formatters;
use crate::provider::Providers;
use crate::provider::Registry;
use crate::provider::RenderTables;
use crate::provider::RequestKind;
use crate::provider::is_valid_name;
use crate::tui::widget::document::decoration::DecorationProvider;
use crate::tui::widget::document::gutter::GutterRenderer;
use crate::tui::widget::document::layout::LayoutProvider;

/// Chains registration for an event via `registrar.on::<E>().call(handler)`.
pub struct EventBinder<'r, 's, P, E> {
    registrar: &'r mut PluginRegistrar<'s, P>,
    _marker: PhantomData<E>,
}

impl<'r, 's, P: Plugin, E: Event> EventBinder<'r, 's, P, E> {
    /// Registers `handler` for this event.
    pub fn call(
        self,
        handler: impl Fn(&mut P, &E::Payload, &mut CtxMut<'_, E::Scope>) -> anyhow::Result<()>
        + Send
        + Sync
        + 'static,
    ) {
        self.registrar.register_handler::<E>(handler);
    }
}

/// Manages event subscriptions for a specific Plugin type `P`.
pub struct PluginRegistrar<'a, P> {
    config: &'a GlobalConfig,
    pub(crate) actions: &'a mut ActionRegistryBuilder,
    keymaps: &'a mut KeymapRegistry,
    catalogs: &'a mut Catalogs,
    registry: &'a mut Registry,
    pub(crate) listeners: HashMap<TypeId, Vec<EventListenerFn<P>>>,
    pub(crate) action_handlers: PluginHandlers<P>,
    pub(crate) requests: HashMap<TypeId, RequestFn<P>>,
    /// The first name that failed to register, which fails the setup.
    pub(crate) error: Option<PluginDispatchError>,
}

/// A plugin's action handlers, by action.
pub(crate) struct PluginHandlers<P> {
    handlers: HashMap<ActionId, ActionHandlerFn<P>>,
}

impl<P> Default for PluginHandlers<P> {
    fn default() -> Self {
        Self { handlers: HashMap::default() }
    }
}

impl<P: Plugin> PluginHandlers<P> {
    pub(crate) fn get(&self, action: &ActionId) -> Option<&ActionHandlerFn<P>> {
        self.handlers.get(action)
    }

    /// Adds `handler` for `A`.
    pub(crate) fn insert<A: Action>(
        &mut self,
        handler: impl Fn(&mut P, &A::Params, &mut CtxMut<'_, InWindow>) -> anyhow::Result<()>
        + Send
        + Sync
        + 'static,
    ) -> Result<(), PluginDispatchError> {
        let action_id = ActionId::of::<A>();
        let trampoline: ActionHandlerFn<P> = Box::new(move |plugin, payload, ctx| {
            let Some(payload) = payload.downcast_ref::<A::Params>() else {
                return Err(PluginDispatchError::ActionPayloadMismatch {
                    action_id,
                    expected: std::any::type_name::<A::Params>(),
                    location: location!(),
                });
            };
            handler(plugin, payload, ctx).map_err(|source| {
                PluginDispatchError::ActionHandlerFailed {
                    action_id,
                    source,
                    location: location!(),
                }
            })
        });
        if self.handlers.insert(action_id, trampoline).is_some() {
            return Err(PluginDispatchError::DuplicateActionHandler {
                action_id,
                location: location!(),
            });
        }
        Ok(())
    }
}

impl<'a, P: Plugin> PluginRegistrar<'a, P> {
    pub(crate) fn new(
        config: &'a GlobalConfig,
        actions: &'a mut ActionRegistryBuilder,
        keymaps: &'a mut KeymapRegistry,
        catalogs: &'a mut Catalogs,
        registry: &'a mut Registry,
    ) -> Self {
        Self {
            config,
            actions,
            keymaps,
            catalogs,
            registry,
            listeners: HashMap::default(),
            action_handlers: PluginHandlers::default(),
            requests: HashMap::default(),
            error: None,
        }
    }

    pub fn config(&self) -> &'a GlobalConfig {
        self.config
    }

    /// Where this plugin binds its default keys. An editor can remove any of them, and its own
    /// bindings win over them.
    pub fn default_keys(&mut self) -> &mut KeymapLayer {
        self.keymaps.default_keys::<P>()
    }

    /// The themes, languages or other definitions of type `T`, to add to or edit.
    ///
    /// Later plugins and the user edit them too, so read the outcome from
    /// [`GlobalRuntime::catalog`](crate::runtime::GlobalRuntime::catalog) once running. A plugin
    /// that owns a kind calls this in `setup` so that the kind is there to read.
    pub fn catalog_mut<E: Entry>(&mut self) -> &mut Catalog<E> {
        self.catalogs.catalog_mut()
    }

    /// Lets `name` stand for `A` in the command palette, in place of anything it stood for. An
    /// editor's own aliases win over a plugin's, and a later plugin's over an earlier one's.
    ///
    /// `A` has to be an action of a widget, an attachment, this plugin or one it requires:
    ///
    /// ```compile_fail,E0277
    /// # use keydo_core::action::{Action, PluginTarget};
    /// # use keydo_core::plugin::{Plugin, registrar::PluginRegistrar};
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
    /// struct Vim;
    /// impl Plugin for Vim {
    ///     type Requires = (); // with `(Git,)` this compiles
    ///
    ///     fn setup(&mut self, registrar: &mut PluginRegistrar<'_, Self>) -> anyhow::Result<()> {
    ///         registrar.alias::<ToggleBlame, _>("blame");
    ///         Ok(())
    ///     }
    /// }
    /// ```
    pub fn alias<A: Action, I>(&mut self, name: &str)
    where
        A::Target: RunsWith<Around<P>, I>,
    {
        self.catalogs.catalog_mut().set(Alias::unchecked::<A>(name));
    }

    /// Routes formatting requests for `name` to `P`'s [`Formatter`] impl, which may serve several
    /// names; a language names one in `editor.format.formatter`. No other plugin may serve `name`.
    ///
    /// `name` is a stable identifier that config refers to: lowercase words of a-z, 0-9 and `_`
    /// joined by dots, such as `lsp`.
    /// An invalid name, or one already taken, fails the plugin's setup.
    pub fn register_formatter(&mut self, name: &'static str)
    where
        P: Formatter,
    {
        self.serve::<Formatters>(name, P::format);
    }

    /// Adds `renderer` beside the text of every document, under `name`, which no other gutter may
    /// have. Gutters run in the order they were registered.
    ///
    /// `name` is a stable identifier reserved for config: lowercase words of a-z, 0-9 and `_`
    /// joined by dots, such as `git.signs`.
    /// An invalid name, or one already taken, fails the plugin's setup.
    pub fn register_gutter(&mut self, name: &'static str, renderer: impl GutterRenderer + 'static) {
        self.provide::<dyn GutterRenderer>("gutter", name, Box::new(renderer), |render| {
            &mut render.gutters
        });
    }

    /// Adds `provider` to style the text of every document, under `name`, as
    /// [`register_gutter`](Self::register_gutter) adds a gutter.
    /// An invalid name, or one already taken, fails the plugin's setup.
    pub fn register_decoration(
        &mut self,
        name: &'static str,
        provider: impl DecorationProvider + 'static,
    ) {
        self.provide::<dyn DecorationProvider>("decoration", name, Box::new(provider), |render| {
            &mut render.decorations
        });
    }

    /// Adds `provider` to put virtual text into every document's layout, under `name`, as
    /// [`register_gutter`](Self::register_gutter) adds a gutter.
    /// An invalid name, or one already taken, fails the plugin's setup.
    pub fn register_layout(&mut self, name: &'static str, provider: impl LayoutProvider + 'static) {
        self.provide::<dyn LayoutProvider>("layout", name, Box::new(provider), |render| {
            &mut render.layouts
        });
    }

    fn serve<K: RequestKind>(
        &mut self,
        name: &'static str,
        handler: impl Fn(&mut P, K::Request, K::Reply, &mut CtxMut<'_, Global>) + Send + Sync + 'static,
    ) {
        if !self.claim(K::KIND, name, |registry, owner| {
            registry.serve::<K>(name, (TypeId::of::<P>(), owner))
        }) {
            return;
        }
        let trampoline: RequestFn<P> = Box::new(move |plugin, payload, ctx| {
            match payload.downcast::<(K::Request, K::Reply)>() {
                Ok(payload) => {
                    let (request, reply) = *payload;
                    handler(plugin, request, reply, ctx);
                }
                Err(_) => tracing::error!("A {} request had another payload", K::KIND),
            }
        });
        self.requests.insert(TypeId::of::<K>(), trampoline);
    }

    fn provide<T: ?Sized>(
        &mut self,
        kind: &'static str,
        name: &'static str,
        provider: Box<T>,
        table: impl FnOnce(&mut RenderTables) -> &mut Providers<T>,
    ) {
        self.claim(kind, name, |registry, owner| {
            table(&mut registry.render).add(name, owner, provider)
        });
    }

    /// Registers `name` with `register`, or keeps why it can't, to fail the setup with.
    fn claim(
        &mut self,
        kind: &'static str,
        name: &'static str,
        register: impl FnOnce(&mut Registry, &'static str) -> Result<(), &'static str>,
    ) -> bool {
        let owner = std::any::type_name::<P>();
        let error = if !is_valid_name(name) {
            InvalidNameSnafu { kind, name }.build()
        } else {
            match register(self.registry, owner) {
                Ok(()) => return true,
                Err(first) => DuplicateNameSnafu { kind, name, first, owner }.build(),
            }
        };
        self.error.get_or_insert(error);
        false
    }

    /// Registers `P`'s actions linked into the binary.
    pub(crate) fn register_linked_actions(&mut self) -> anyhow::Result<()> {
        crate::action::registration::register_plugin(self.actions, &mut self.action_handlers)
    }

    /// Listens for an event in its own scope. Only window events give the handler a window.
    ///
    /// ```
    /// use keydo_core::buffer::events::BufferOpened;
    /// # use keydo_core::plugin::{Plugin, registrar::PluginRegistrar};
    /// # fn listen<P: Plugin>(registrar: &mut PluginRegistrar<'_, P>) {
    /// registrar.on::<BufferOpened>().call(|_plugin, id, _ctx| {
    ///     tracing::debug!(?id, "Buffer opened");
    ///     Ok(())
    /// });
    /// # }
    /// ```
    pub fn on<'r, E: Event>(&'r mut self) -> EventBinder<'r, 'a, P, E> {
        EventBinder { registrar: self, _marker: PhantomData }
    }

    /// Internal helper to register the actual handler logic.
    fn register_handler<E: Event>(
        &mut self,
        handler: impl Fn(&mut P, &E::Payload, &mut CtxMut<'_, E::Scope>) -> anyhow::Result<()>
        + Send
        + Sync
        + 'static,
    ) {
        let event_type = TypeId::of::<E>();
        let trampoline: EventListenerFn<P> = Box::new(
            move |plugin: &mut P, any_payload: &(dyn Any + Send + Sync), ctx: EventCtx<'_, '_>| {
                let Some(payload) = any_payload.downcast_ref::<E::Payload>() else {
                    tracing::error!(
                        "Could not deliver {} with a payload of another type",
                        type_name::<E>()
                    );
                    return Ok(());
                };
                let Some(ctx) = <E::Scope as EventSealed>::narrow(ctx) else {
                    tracing::error!("Could not deliver {} in another scope", type_name::<E>());
                    return Ok(());
                };
                handler(plugin, payload, ctx).map_err(|source| {
                    PluginDispatchError::EventHandlerFailed {
                        event_name: type_name::<E>(),
                        source,
                        location: location!(),
                    }
                })
            },
        );
        self.listeners.entry(event_type).or_default().push(trampoline);
    }
}

#[cfg(test)]
mod tests {
    use std::any::TypeId;

    use super::PluginHandlers;
    use crate::action::Action;
    use crate::action::ActionId;
    use crate::action::PluginTarget;
    use crate::action::registration::register;
    use crate::action::registry::ActionKind;
    use crate::action::registry::ActionRegistry;
    use crate::action::registry::ActionRegistryBuilder;
    use crate::action::registry::ActionRegistryError;
    use crate::action::registry::RegisterActionError;
    use crate::context::CtxMut;
    use crate::context::InWindow;
    use crate::plugin::Plugin;

    struct CountingPlugin;
    impl Plugin for CountingPlugin {
        type Requires = ();
    }

    struct OtherPlugin;
    impl Plugin for OtherPlugin {
        type Requires = ();
    }

    struct CountingAction;
    impl Action for CountingAction {
        const ID: &'static str = "test.counting.action";
        const TITLE: &'static str = "Counting Action";
        const DESCRIPTION: &'static str = "Owned by CountingPlugin.";
        const CATEGORY: &'static str = "test";
        type Params = ();
        type Target = PluginTarget<CountingPlugin>;
    }

    fn count(_: &mut CountingPlugin, _: &(), _: &mut CtxMut<'_, InWindow>) -> anyhow::Result<()> {
        Ok(())
    }

    fn register_counting_into(builder: &mut ActionRegistryBuilder) {
        let mut handlers = PluginHandlers::<CountingPlugin>::default();
        register::<CountingAction>(builder, &mut handlers, count).expect("counting registers");
        assert!(handlers.get(&ActionId::of::<CountingAction>()).is_some(), "with its handler");
    }

    #[test]
    fn a_plugin_action_registered_outside_its_plugin_is_refused() {
        let mut builder = ActionRegistryBuilder::new();
        let mut handlers = PluginHandlers::<OtherPlugin>::default();

        let result = register::<CountingAction>(&mut builder, &mut handlers, count);

        assert!(result.is_err(), "another plugin's handlers cannot take it");
        assert!(builder.finish().get(&ActionId::of::<CountingAction>()).is_none());
    }

    #[test]
    fn a_plugin_action_records_its_plugin_as_owner() {
        let mut builder = ActionRegistryBuilder::new();
        register_counting_into(&mut builder);
        let registry: ActionRegistry = builder.finish();

        let registered = registry.get(&ActionId::new("test.counting.action")).unwrap();
        match &registered.kind {
            ActionKind::Plugin { owner, owner_name } => {
                assert_eq!(
                    *owner,
                    TypeId::of::<CountingPlugin>(),
                    "registry should store the registrar's plugin TypeId as the owner",
                );
                assert!(
                    owner_name.contains("CountingPlugin"),
                    "owner_name should include the plugin's type name, got {owner_name:?}",
                );
            }
            other => panic!("expected Plugin kind, got {other:?}"),
        }
    }

    #[test]
    fn a_second_registration_of_one_id_is_refused() {
        let mut builder = ActionRegistryBuilder::new();
        register_counting_into(&mut builder);

        let result = builder.register_plugin_action::<CountingAction>();
        assert!(
            matches!(
                result,
                Err(ActionRegistryError::Register {
                    source: RegisterActionError::DuplicateActionId { .. },
                })
            ),
            "second register_plugin_action for the same id should fail with DuplicateActionId, got {result:?}",
        );
    }
}
