//! The plugin registrar: every plugin is given a `PluginRegistrar<'_, P>` for
//! the duration of its `setup` callback. The registrar owns the typed maps of
//! listeners and action handlers; the runner consumes the type-erased version
//! in `PluginWrapper<P>` (see `super::wrapper`).

use std::any::Any;
use std::any::TypeId;
use std::marker::PhantomData;
use std::sync::Arc;

use ahash::HashMap;
use snafu::location;

use crate::action::Action;
use crate::action::ActionId;
use crate::action::registry::ActionRegistryBuilder;
use crate::catalog::Catalog;
use crate::catalog::Catalogs;
use crate::catalog::Entry;
use crate::config::GlobalConfig;
use crate::context::CtxMut;
use crate::context::EventCtx;
use crate::context::InWindow;
use crate::context::scope::EventSealed;
use crate::event::Event;
use crate::formatting::plumbing::FormatterRegistry;
use crate::keymap::KeymapRegistry;
use crate::plugin::ActionHandlerFn;
use crate::plugin::EventListenerFn;
use crate::plugin::Plugin;
use crate::plugin::PluginDispatchError;
use crate::tui::widget::document::decoration::DecorationProvider;
use crate::tui::widget::document::decoration::GlobalDecorationRegistry;
use crate::tui::widget::document::gutter::GlobalGutterRegistry;
use crate::tui::widget::document::gutter::GutterRenderer;
use crate::tui::widget::document::layout::GlobalLayoutRegistry;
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

/// The registries every plugin adds its providers to, shared by all of them.
#[doc(hidden)]
#[derive(Clone)]
pub struct Registries {
    pub gutters: Arc<GlobalGutterRegistry>,
    pub decorations: Arc<GlobalDecorationRegistry>,
    pub layouts: Arc<GlobalLayoutRegistry>,
    pub formatters: Arc<FormatterRegistry>,
}

impl Default for Registries {
    fn default() -> Self {
        Self {
            gutters: Arc::new(GlobalGutterRegistry::new()),
            decorations: Arc::new(GlobalDecorationRegistry::new()),
            layouts: Arc::new(GlobalLayoutRegistry::new()),
            formatters: Arc::default(),
        }
    }
}

/// Manages event subscriptions for a specific Plugin type `P`.
pub struct PluginRegistrar<'a, P> {
    config: &'a GlobalConfig,
    pub(crate) actions: &'a mut ActionRegistryBuilder,
    keymaps: &'a mut KeymapRegistry,
    catalogs: &'a mut Catalogs,
    registries: Registries,
    pub(crate) listeners: HashMap<TypeId, Vec<EventListenerFn<P>>>,
    pub(crate) action_handlers: PluginHandlers<P>,
}

/// A plugin's action handlers, by action.
#[doc(hidden)]
pub struct PluginHandlers<P> {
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
                    expected: TypeId::of::<A::Params>(),
                    actual: payload.type_id(),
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
    #[doc(hidden)]
    pub fn new(
        config: &'a GlobalConfig,
        actions: &'a mut ActionRegistryBuilder,
        keymaps: &'a mut KeymapRegistry,
        catalogs: &'a mut Catalogs,
        registries: Registries,
    ) -> Self {
        Self {
            config,
            actions,
            keymaps,
            catalogs,
            registries,
            listeners: HashMap::default(),
            action_handlers: PluginHandlers::default(),
        }
    }

    pub fn config(&self) -> &'a GlobalConfig {
        self.config
    }

    pub fn keymaps_mut(&mut self) -> &mut KeymapRegistry {
        self.keymaps
    }

    /// The themes, languages or other definitions of type `T`, to add to or edit.
    ///
    /// Later plugins and the user edit them too, so read the outcome from
    /// [`GlobalRuntime::catalog`](crate::runtime::GlobalRuntime::catalog) once running. A plugin
    /// that owns a kind calls this in `setup` so that the kind is there to read.
    pub fn catalog_mut<E: Entry>(&mut self) -> &mut Catalog<E> {
        self.catalogs.catalog_mut()
    }

    pub fn register_gutter<R>(&mut self, renderer: R)
    where
        R: GutterRenderer + 'static,
    {
        self.registries.gutters.register(Box::new(renderer));
    }

    pub fn register_decoration<D>(&mut self, provider: D)
    where
        D: DecorationProvider + 'static,
    {
        self.registries.decorations.register(Box::new(provider));
    }

    pub fn register_layout<L>(&mut self, provider: L)
    where
        L: LayoutProvider + 'static,
    {
        self.registries.layouts.register(Box::new(provider));
    }

    pub(crate) fn formatters(&self) -> &FormatterRegistry {
        &self.registries.formatters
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
                    tracing::error!("Payload type mismatch for event {:?}", event_type);
                    return Ok(());
                };
                let Some(ctx) = <E::Scope as EventSealed>::narrow(ctx) else {
                    tracing::error!("event {:?} delivered with the wrong scope", event_type);
                    return Ok(());
                };
                handler(plugin, payload, ctx).map_err(|source| {
                    PluginDispatchError::EventHandlerFailed {
                        event_type,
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
        assert!(builder.finish().unwrap().get(&ActionId::of::<CountingAction>()).is_none());
    }

    #[test]
    fn a_plugin_action_records_its_plugin_as_owner() {
        let mut builder = ActionRegistryBuilder::new();
        register_counting_into(&mut builder);
        let registry: ActionRegistry = builder.finish().unwrap();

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
