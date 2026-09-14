//! The plugin registrar: every plugin is given a `PluginRegistrar<'_, P>` for
//! the duration of its `setup` callback. The registrar owns the typed maps of
//! listeners and action handlers; the runner consumes the type-erased version
//! in `PluginWrapper<P>` (see `super::wrapper`).

use std::any::Any;
use std::any::TypeId;
use std::marker::PhantomData;
use std::sync::Arc;

use ahash::HashMap;
use snafu::ResultExt;
use snafu::location;

use crate::action::ActionId;
use crate::action::ActionRegistryBuilder;
use crate::action::KeydoAction;
use crate::action::PluginActionOutcome;
use crate::action::PluginTargetOf;
use crate::config::GlobalConfig;
use crate::context::ExecutionContext;
use crate::context::KeydoContext;
use crate::event::Global;
use crate::event::KeydoEvent;
use crate::event::PerWindow;
use crate::keymap::KeymapRegistry;
use crate::plugin::ActionHandlerFn;
use crate::plugin::EventListenerFn;
use crate::plugin::Plugin;
use crate::plugin::PluginActionRegistration;
use crate::plugin::PluginDispatchError;
use crate::plugin::PluginResult;
use crate::plugin::WindowEventListenerFn;
use crate::plugin::handler::ActionHandler;
use crate::plugin::handler::EventHandler;
use crate::plugin::handler::WindowEventHandler;
use crate::tui::widget::document::decoration::DecorationProvider;
use crate::tui::widget::document::decoration::GlobalDecorationRegistry;
use crate::tui::widget::document::gutter::GlobalGutterRegistry;
use crate::tui::widget::document::gutter::GutterRenderer;

/// Helper struct used to chain event registration via
/// `registrar.on::<Event>().call(handler)`.
/// Chains registration for a [`PerWindow`] event via `registrar.on_window::<E>().call(handler)`.
pub struct WindowEventBinder<'r, 's, P, E> {
    pub registrar: &'r mut PluginRegistrar<'s, P>,
    _marker: PhantomData<E>,
}

impl<'r, 's, P: Plugin, E: KeydoEvent<Scope = PerWindow>> WindowEventBinder<'r, 's, P, E> {
    /// Registers the handler. Same four shapes as [`EventBinder::call`], but the context is a
    /// full [`ExecutionContext`].
    pub fn call<H, M>(self, handler: H)
    where
        H: WindowEventHandler<P, E, M> + 'static,
        E::Payload: Send + Sync + 'static,
    {
        self.registrar.register_window_handler::<E, H, M>(handler);
    }
}

pub struct EventBinder<'r, 's, P, E> {
    pub registrar: &'r mut PluginRegistrar<'s, P>,
    _marker: PhantomData<E>,
}

impl<'r, 's, P: Plugin, E: KeydoEvent<Scope = Global>> EventBinder<'r, 's, P, E> {
    /// Registers the specific handler for this event.
    ///
    /// The handler can be a closure or function with one of four signatures:
    /// 1. `fn(payload: &E::Payload)`
    /// 2. `fn(plugin: &mut P, payload: &E::Payload)`
    /// 3. `fn(payload: &E::Payload, ctx: &mut dyn ExecutionContext)`
    /// 4. `fn(plugin: &mut P, payload: &E::Payload, ctx: &mut dyn ExecutionContext)`
    pub fn call<H, M>(self, handler: H)
    where
        H: EventHandler<P, E, M> + 'static,
        E::Payload: Send + Sync + 'static,
    {
        self.registrar.register_handler::<E, H, M>(handler);
    }
}

/// Manages event subscriptions for a specific Plugin type `P`.
pub struct PluginRegistrar<'a, P> {
    config: &'a GlobalConfig,
    pub(crate) actions: &'a mut ActionRegistryBuilder,
    keymaps: &'a mut KeymapRegistry,
    gutters: Arc<GlobalGutterRegistry>,
    decorations: Arc<GlobalDecorationRegistry>,
    pub listeners: HashMap<TypeId, Vec<EventListenerFn<P>>>,
    pub window_listeners: HashMap<TypeId, Vec<WindowEventListenerFn<P>>>,
    pub action_handlers: HashMap<ActionId, (std::any::TypeId, ActionHandlerFn<P>)>,
}

impl<'a, P: Plugin> PluginRegistrar<'a, P> {
    pub fn new(
        config: &'a GlobalConfig,
        actions: &'a mut ActionRegistryBuilder,
        keymaps: &'a mut KeymapRegistry,
        gutters: Arc<GlobalGutterRegistry>,
        decorations: Arc<GlobalDecorationRegistry>,
    ) -> Self {
        Self {
            config,
            actions,
            keymaps,
            gutters,
            decorations,
            listeners: HashMap::default(),
            window_listeners: HashMap::default(),
            action_handlers: HashMap::default(),
        }
    }

    pub fn config(&self) -> &'a GlobalConfig {
        self.config
    }

    pub fn keymaps_mut(&mut self) -> &mut KeymapRegistry {
        self.keymaps
    }

    pub fn register_gutter<R>(&mut self, renderer: R)
    where
        R: GutterRenderer + 'static,
    {
        self.gutters.register(Box::new(renderer));
    }

    pub fn register_decoration<D>(&mut self, provider: D)
    where
        D: DecorationProvider + 'static,
    {
        self.decorations.register(Box::new(provider));
    }

    pub fn register_inventory_actions(&mut self) -> PluginResult
    where
        P: 'static,
    {
        let ptr = self as *mut PluginRegistrar<'a, P> as *mut ();
        for registration in crate::plugin::__inventory::iter::<PluginActionRegistration>() {
            if registration.plugin == TypeId::of::<P>() {
                (registration.register)(ptr)?;
            }
        }
        Ok(())
    }

    pub fn register_action<A, H, M>(&mut self, handler: H) -> PluginResult
    where
        A: KeydoAction,
        A::Target: PluginTargetOf,
        H: ActionHandler<P, A, M> + 'static,
    {
        self.register_typed_action::<A, H, M>(handler)
    }

    /// Listens for an event that is not about a window, such as a buffer being opened or a
    /// language server answering. The handler is given a [`KeydoContext`], which has no window
    /// in it to read.
    ///
    /// ```ignore
    /// registrar.on::<OpenedBuffer>().call(Self::on_buffer_opened);
    /// ```
    pub fn on<'r, E: KeydoEvent<Scope = Global>>(&'r mut self) -> EventBinder<'r, 'a, P, E> {
        EventBinder { registrar: self, _marker: PhantomData }
    }

    /// Listens for a [`PerWindow`] event: input a window received, or a refresh for a widget
    /// it holds. The handler is given a full [`ExecutionContext`], with that window.
    ///
    /// ```ignore
    /// registrar.on_window::<WindowOpened>().call(Self::on_window_opened);
    /// ```
    pub fn on_window<'r, E: KeydoEvent<Scope = PerWindow>>(
        &'r mut self,
    ) -> WindowEventBinder<'r, 'a, P, E> {
        WindowEventBinder { registrar: self, _marker: PhantomData }
    }

    /// Internal helper to register the actual handler logic.
    fn register_handler<E, H, M>(&mut self, handler: H)
    where
        E: KeydoEvent<Scope = Global>,
        E::Payload: Send + Sync + 'static,
        H: EventHandler<P, E, M> + 'static,
    {
        let event_type = TypeId::of::<E>();
        let trampoline: EventListenerFn<P> = Box::new(
            move |plugin: &mut P,
                  any_payload: &(dyn Any + Send + Sync),
                  ctx: &mut dyn KeydoContext| {
                let Some(payload) = any_payload.downcast_ref::<E::Payload>() else {
                    tracing::error!("Payload type mismatch for event {:?}", event_type);
                    return Ok(());
                };
                handler.call(plugin, payload, ctx).map_err(|source| {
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

    /// The same, for an event that carries its window.
    fn register_window_handler<E, H, M>(&mut self, handler: H)
    where
        E: KeydoEvent<Scope = PerWindow>,
        E::Payload: Send + Sync + 'static,
        H: WindowEventHandler<P, E, M> + 'static,
    {
        let event_type = TypeId::of::<E>();
        let trampoline: WindowEventListenerFn<P> = Box::new(
            move |plugin: &mut P,
                  any_payload: &(dyn Any + Send + Sync),
                  ctx: &mut dyn ExecutionContext| {
                let Some(payload) = any_payload.downcast_ref::<E::Payload>() else {
                    tracing::error!("Payload type mismatch for event {:?}", event_type);
                    return Ok(());
                };
                handler.call(plugin, payload, ctx).map_err(|source| {
                    PluginDispatchError::EventHandlerFailed {
                        event_type,
                        source,
                        location: location!(),
                    }
                })
            },
        );
        self.window_listeners.entry(event_type).or_default().push(trampoline);
    }

    pub fn register_typed_action<A, H, M>(&mut self, handler: H) -> PluginResult
    where
        A: KeydoAction,
        A::Target: PluginTargetOf,
        H: ActionHandler<P, A, M> + 'static,
    {
        self.register_typed_action_internal::<A, H, M>(handler).map_err(|err| err.into())
    }

    fn register_typed_action_internal<A, H, M>(
        &mut self,
        handler: H,
    ) -> Result<(), PluginDispatchError>
    where
        A: KeydoAction,
        A::Target: PluginTargetOf,
        H: ActionHandler<P, A, M> + 'static,
    {
        // `P` is the registrar's plugin type; `register_plugin_action` derives
        // `<A::Target as PluginTargetOf>::Plugin` statically, which equals `P`.
        self.actions.register_plugin_action::<A>().context(crate::plugin::ActionRegistrySnafu)?;

        let action_id = ActionId::new(A::ID);
        let params_type = std::any::TypeId::of::<A::Params>();
        let trampoline = Box::new(
            move |plugin: &mut P,
                  payload: &(dyn Any + Send + Sync),
                  ctx: &mut dyn ExecutionContext|
                  -> Result<PluginActionOutcome, PluginDispatchError> {
                let Some(payload) = payload.downcast_ref::<A::Params>() else {
                    return Err(PluginDispatchError::ActionPayloadMismatch {
                        action_id,
                        expected: params_type,
                        actual: payload.type_id(),
                        location: location!(),
                    });
                };
                handler.call(plugin, payload, ctx).map_err(|source| {
                    PluginDispatchError::ActionHandlerFailed {
                        action_id,
                        source,
                        location: location!(),
                    }
                })
            },
        );

        let prev = self.action_handlers.insert(action_id, (params_type, trampoline));
        if prev.is_some() {
            return Err(PluginDispatchError::DuplicateActionHandler {
                action_id,
                location: location!(),
            });
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::any::TypeId;
    use std::sync::Arc;

    use crate::action::ActionId;
    use crate::action::ActionKind;
    use crate::action::ActionRegistry;
    use crate::action::ActionRegistryBuilder;
    use crate::action::KeydoAction;
    use crate::action::PluginActionOutcome;
    use crate::action::PluginActionResult;
    use crate::action::PluginTarget;
    use crate::context::ExecutionContext;
    use crate::keymap::KeymapRegistry;
    use crate::plugin::Plugin;
    use crate::plugin::PluginRegistrar;

    struct CountingPlugin;
    impl Plugin for CountingPlugin {
        type Requires = crate::requires![];
    }

    struct CountingAction;
    impl KeydoAction for CountingAction {
        const ID: &'static str = "test.counting.action";
        const TITLE: &'static str = "Counting Action";
        const DESCRIPTION: &'static str = "Owned by CountingPlugin.";
        const CATEGORY: &'static str = "test";
        type Params = ();
        type Target = PluginTarget<CountingPlugin>;
    }

    // A trivial config so the registrar's lifetime parameters check.
    fn keydo_core_config() -> crate::config::GlobalConfig {
        crate::config::GlobalConfig {
            editor_movement: Arc::new(crate::tui::widget::editor::NoopEditorMovementFactory),
            editor: crate::config::EditorConfig::default(),
            leader: crate::keymap::default_leader_sequence(),
            multiplexer: crate::multiplexer::MultiplexerConfig::new(
                crate::multiplexer::CommandTemplate { program: "true", args: &["{script}"] },
                crate::multiplexer::CommandTemplate { program: "true", args: &["{script}"] },
            )
            .expect("multiplexer config"),
            theme: crate::config::ThemeConfig::default(),
        }
    }

    fn register_counting_into(builder: &mut ActionRegistryBuilder) {
        let config = keydo_core_config();
        let mut keymaps = KeymapRegistry::new();
        let gutters = Arc::new(crate::tui::widget::document::gutter::GlobalGutterRegistry::new());
        let decorations =
            Arc::new(crate::tui::widget::document::decoration::GlobalDecorationRegistry::new());
        let mut registrar = PluginRegistrar::<CountingPlugin>::new(
            &config,
            builder,
            &mut keymaps,
            gutters,
            decorations,
        );
        registrar
            .register_typed_action::<CountingAction, _, _>(
                |_plugin: &mut CountingPlugin,
                 _payload: &(),
                 _ctx: &mut dyn ExecutionContext|
                 -> PluginActionResult { Ok(PluginActionOutcome::Done) },
            )
            .unwrap();
        drop(registrar);
    }

    #[test]
    fn register_typed_action_stores_owning_plugin_type_id() {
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
    fn register_typed_action_rejects_duplicate_action_id() {
        let mut builder = ActionRegistryBuilder::new();
        register_counting_into(&mut builder);

        let result = builder.register_plugin_action::<CountingAction>();
        assert!(
            matches!(
                result,
                Err(crate::action::ActionRegistryError::Register {
                    source: crate::action::RegisterActionError::DuplicateActionId { .. },
                })
            ),
            "second register_plugin_action for the same id should fail with DuplicateActionId, got {result:?}",
        );
    }
}
