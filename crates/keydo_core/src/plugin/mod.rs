pub mod context;

/// Re-exports of dependencies that must stay in sync
pub mod deps {
    pub use anyhow;
    pub use clap;
    pub use crossterm;
    pub use ratatui;
    pub use serde;
    pub use tracing;
}

use std::any::Any;
use std::any::TypeId;
use std::marker::PhantomData;
use std::sync::Arc;

use ahash::HashMap;
use snafu::Location;
use snafu::ResultExt;
use snafu::Snafu;
use snafu::location;

use crate::action::ActionId;
use crate::action::ActionRegistryBuilder;
use crate::action::ActionRegistryError;
use crate::action::KeydoAction;
use crate::action::PluginActionOutcome;
use crate::action::PluginActionResult;
use crate::action::PluginTargetOf;
use crate::config::GlobalConfig;
use crate::event::KeydoEvent;
use crate::keymap::KeymapRegistry;
use crate::plugin::context::PluginExecutionContext;
use crate::tui::widget::document::gutter::GlobalGutterRegistry;
use crate::tui::widget::document::gutter::GutterRenderer;

pub struct PluginActionRegistration {
    pub plugin: TypeId,
    pub register: fn(*mut ()) -> PluginResult,
}

inventory::collect!(PluginActionRegistration);
pub use inventory as __inventory;

pub type PluginResult = anyhow::Result<()>;

#[derive(Debug, Snafu)]
#[snafu(visibility(pub))]
pub enum PluginDispatchError {
    #[snafu(display("Failed to register plugin action"))]
    ActionRegistry {
        #[snafu(implicit)]
        location: Location,
        source: ActionRegistryError,
    },

    #[snafu(display("Duplicate action handler for {action_id:?}"))]
    DuplicateActionHandler {
        #[snafu(implicit)]
        location: Location,
        action_id: ActionId,
    },

    #[snafu(display(
        "Action payload type mismatch for {action_id:?}: expected {expected:?}, got {actual:?}"
    ))]
    ActionPayloadMismatch {
        #[snafu(implicit)]
        location: Location,
        action_id: ActionId,
        expected: TypeId,
        actual: TypeId,
    },

    #[snafu(display("Plugin event handler failed for event {event_type:?}"))]
    EventHandlerFailed {
        #[snafu(implicit)]
        location: Location,
        event_type: TypeId,
        source: anyhow::Error,
    },

    #[snafu(display("Plugin action handler failed for action {action_id:?}"))]
    ActionHandlerFailed {
        #[snafu(implicit)]
        location: Location,
        action_id: ActionId,
        source: anyhow::Error,
    },
}

/// The core trait that all Plugins must implement.
pub trait Plugin: Sized + Send + Sync + 'static {
    /// Called when the plugin is being initialized.
    /// Use the registrar to subscribe to events, etc...
    fn setup(&mut self, _registrar: &mut PluginRegistrar<'_, Self>) -> PluginResult {
        Ok(())
    }
}

/// Helper struct used to chain event registration.
/// Created via `registrar.on::<Event>()`.
pub struct EventBinder<'r, 's, P, E> {
    pub registrar: &'r mut PluginRegistrar<'s, P>,
    _marker: PhantomData<E>,
}

impl<'r, 's, P: Plugin, E: KeydoEvent> EventBinder<'r, 's, P, E> {
    /// Registers the specific handler for this event.
    ///
    /// The handler can be a closure or function with one of four signatures:
    /// 1. `fn(payload: &E::Payload)`
    /// 2. `fn(plugin: &mut P, payload: &E::Payload)`
    /// 3. `fn(payload: &E::Payload, ctx: &mut PluginExecutionContext)`
    /// 4. `fn(plugin: &mut P, payload: &E::Payload, ctx: &mut PluginExecutionContext)`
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
    pub listeners: HashMap<
        TypeId,
        Vec<
            Box<
                dyn Fn(
                        &mut P,
                        &(dyn Any + Send + Sync),
                        &mut PluginExecutionContext,
                    ) -> Result<(), PluginDispatchError>
                    + Send
                    + Sync,
            >,
        >,
    >,
    pub action_handlers: HashMap<
        ActionId,
        (
            std::any::TypeId,
            Box<
                dyn Fn(
                        &mut P,
                        &(dyn Any + Send + Sync),
                        &mut PluginExecutionContext,
                    ) -> Result<PluginActionOutcome, PluginDispatchError>
                    + Send
                    + Sync,
            >,
        ),
    >,
}

impl<'a, P: Plugin> PluginRegistrar<'a, P> {
    pub fn new(
        config: &'a GlobalConfig,
        actions: &'a mut ActionRegistryBuilder,
        keymaps: &'a mut KeymapRegistry,
        gutters: Arc<GlobalGutterRegistry>,
    ) -> Self {
        Self {
            config,
            actions,
            keymaps,
            gutters,
            listeners: HashMap::default(),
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

    /// Selects an event type to listen for.
    ///
    /// # Example
    /// registrar.on::<OpenedBuffer>().call(Self::on_buffer_opened);
    /// ```
    pub fn on<'r, E: KeydoEvent>(&'r mut self) -> EventBinder<'r, 'a, P, E> {
        EventBinder { registrar: self, _marker: PhantomData }
    }

    /// Internal helper to register the actual handler logic.
    fn register_handler<E, H, M>(&mut self, handler: H)
    where
        E: KeydoEvent,
        E::Payload: Send + Sync + 'static,
        H: EventHandler<P, E, M> + 'static,
    {
        let event_type = TypeId::of::<E>();

        // The "Trampoline":
        // 1. Accepts generic `dyn Any` from the engine.
        // 2. Downcasts it to the concrete `E::Payload`.
        // 3. Passes it along with the `PluginExecutionContext` to the user's strongly-typed
        //    handler.
        let trampoline = Box::new(
            move |plugin: &mut P,
                  any_payload: &(dyn Any + Send + Sync),
                  ctx: &mut PluginExecutionContext| {
                if let Some(payload) = any_payload.downcast_ref::<E::Payload>() {
                    handler.call(plugin, payload, ctx).map_err(|source| {
                        PluginDispatchError::EventHandlerFailed {
                            event_type,
                            source,
                            location: location!(),
                        }
                    })
                } else {
                    tracing::error!("Payload type mismatch for event {:?}", event_type);
                    Ok(())
                }
            },
        );

        self.listeners.entry(event_type).or_default().push(trampoline);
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
        // The owning plugin type is known statically here (it's the generic
        // parameter `P` of this registrar). Flow it into the registry so the
        // runner can build a direct ActionId -> plugin dispatch index at
        // construction time without consulting every loaded plugin at runtime.
        let owner = TypeId::of::<P>();
        let owner_name = std::any::type_name::<P>();
        self.actions.register_plugin_action::<A>(owner, owner_name).context(ActionRegistrySnafu)?;

        let action_id = ActionId::new(A::ID);
        let params_type = std::any::TypeId::of::<A::Params>();
        let trampoline = Box::new(
            move |plugin: &mut P,
                  payload: &(dyn Any + Send + Sync),
                  ctx: &mut PluginExecutionContext|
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

// --- Handler Traits & Markers ---
// These traits and markers normalize different function signatures
// (stateless/stateful, with/without context) into a single `call` signature.

pub trait EventHandler<P, E: KeydoEvent, M>: Send + Sync {
    fn call(
        &self,
        plugin: &mut P,
        payload: &E::Payload,
        ctx: &mut PluginExecutionContext,
    ) -> PluginResult;
}

// Marker types to disambiguate trait implementations.
pub struct Stateless;
pub struct Stateful;
pub struct StatelessWithContext;
pub struct StatefulWithContext;

// Impl for: fn(&Payload)
impl<P, E, F> EventHandler<P, E, Stateless> for F
where
    E: KeydoEvent,
    F: Fn(&E::Payload) -> PluginResult + Send + Sync,
{
    fn call(
        &self,
        _plugin: &mut P,
        payload: &E::Payload,
        _ctx: &mut PluginExecutionContext,
    ) -> PluginResult {
        (self)(payload)
    }
}

// Impl for: fn(&mut P, &Payload)
impl<P, E, F> EventHandler<P, E, Stateful> for F
where
    E: KeydoEvent,
    F: Fn(&mut P, &E::Payload) -> PluginResult + Send + Sync,
{
    fn call(
        &self,
        plugin: &mut P,
        payload: &E::Payload,
        _ctx: &mut PluginExecutionContext,
    ) -> PluginResult {
        (self)(plugin, payload)
    }
}

// Impl for: fn(&Payload, &mut PluginExecutionContext)
impl<P, E, F> EventHandler<P, E, StatelessWithContext> for F
where
    E: KeydoEvent,
    F: Fn(&E::Payload, &mut PluginExecutionContext) -> PluginResult + Send + Sync,
{
    fn call(
        &self,
        _plugin: &mut P,
        payload: &E::Payload,
        ctx: &mut PluginExecutionContext,
    ) -> PluginResult {
        (self)(payload, ctx)
    }
}

// Impl for: fn(&mut P, &Payload, &mut PluginExecutionContext)
impl<P, E, F> EventHandler<P, E, StatefulWithContext> for F
where
    E: KeydoEvent,
    F: Fn(&mut P, &E::Payload, &mut PluginExecutionContext) -> PluginResult + Send + Sync,
{
    fn call(
        &self,
        plugin: &mut P,
        payload: &E::Payload,
        ctx: &mut PluginExecutionContext,
    ) -> PluginResult {
        (self)(plugin, payload, ctx)
    }
}

pub trait ActionHandler<P, A: KeydoAction, M>: Send + Sync {
    fn call(
        &self,
        plugin: &mut P,
        payload: &A::Params,
        ctx: &mut PluginExecutionContext,
    ) -> PluginActionResult;
}

pub struct StatelessAction;
pub struct StatefulAction;
pub struct StatelessActionWithContext;
pub struct StatefulActionWithContext;

impl<P, A, F> ActionHandler<P, A, StatelessAction> for F
where
    A: KeydoAction,
    F: Fn(&A::Params) -> PluginActionResult + Send + Sync,
{
    fn call(
        &self,
        _plugin: &mut P,
        payload: &A::Params,
        _ctx: &mut PluginExecutionContext,
    ) -> PluginActionResult {
        (self)(payload)
    }
}

impl<P, A, F> ActionHandler<P, A, StatefulAction> for F
where
    A: KeydoAction,
    F: Fn(&mut P, &A::Params) -> PluginActionResult + Send + Sync,
{
    fn call(
        &self,
        plugin: &mut P,
        payload: &A::Params,
        _ctx: &mut PluginExecutionContext,
    ) -> PluginActionResult {
        (self)(plugin, payload)
    }
}

impl<P, A, F> ActionHandler<P, A, StatelessActionWithContext> for F
where
    A: KeydoAction,
    F: Fn(&A::Params, &mut PluginExecutionContext) -> PluginActionResult + Send + Sync,
{
    fn call(
        &self,
        _plugin: &mut P,
        payload: &A::Params,
        ctx: &mut PluginExecutionContext,
    ) -> PluginActionResult {
        (self)(payload, ctx)
    }
}

impl<P, A, F> ActionHandler<P, A, StatefulActionWithContext> for F
where
    A: KeydoAction,
    F: Fn(&mut P, &A::Params, &mut PluginExecutionContext) -> PluginActionResult + Send + Sync,
{
    fn call(
        &self,
        plugin: &mut P,
        payload: &A::Params,
        ctx: &mut PluginExecutionContext,
    ) -> PluginActionResult {
        (self)(plugin, payload, ctx)
    }
}

// --- Type Erasure ---

/// A trait object safe interface for the engine to hold plugins.
pub trait RunnablePlugin: Send + Sync + 'static {
    /// Stable identity of the wrapped plugin type.
    ///
    /// Used by the runner to build its `ActionId -> plugin index` dispatch
    /// table at construction: the registry stores each `ActionKind::Plugin`'s
    /// owner as a [`TypeId`], and the runner translates that to a slot in its
    /// plugin list via this method. Implementors return `TypeId::of::<P>()`
    /// for their concrete plugin type `P`.
    fn type_id(&self) -> TypeId;

    fn handle_event(
        &mut self,
        event_type: TypeId,
        payload: &(dyn Any + Send + Sync),
        ctx: &mut PluginExecutionContext,
    ) -> Result<(), PluginDispatchError>;

    /// Handle a plugin action.
    ///
    /// The runner dispatches plugin actions directly to the owning plugin
    /// (using the `ActionId -> plugin index` table it builds at construction),
    /// so this method is only ever called with an action id the wrapper
    /// registered for. Returning `Ok(outcome)` is the success path; an `Err`
    /// propagates the failure to the runner's error reporting.
    fn handle_action(
        &mut self,
        action_id: &ActionId,
        payload: &(dyn Any + Send + Sync),
        ctx: &mut PluginExecutionContext,
    ) -> Result<PluginActionOutcome, PluginDispatchError>;
}

/// Wraps a concrete plugin instance and its listeners.
/// This bridges the typed world (P) and the type-erased world (Keydo Engine).
pub struct PluginWrapper<P: Plugin> {
    pub instance: P,
    pub listeners: HashMap<
        TypeId,
        Vec<
            Box<
                dyn Fn(
                        &mut P,
                        &(dyn Any + Send + Sync),
                        &mut PluginExecutionContext,
                    ) -> Result<(), PluginDispatchError>
                    + Send
                    + Sync,
            >,
        >,
    >,
    pub action_handlers: HashMap<
        ActionId,
        (
            std::any::TypeId,
            Box<
                dyn Fn(
                        &mut P,
                        &(dyn Any + Send + Sync),
                        &mut PluginExecutionContext,
                    ) -> Result<PluginActionOutcome, PluginDispatchError>
                    + Send
                    + Sync,
            >,
        ),
    >,
}

impl<P: Plugin> RunnablePlugin for PluginWrapper<P> {
    fn type_id(&self) -> TypeId {
        TypeId::of::<P>()
    }

    fn handle_event(
        &mut self,
        event_type: TypeId,
        payload: &(dyn Any + Send + Sync),
        ctx: &mut PluginExecutionContext,
    ) -> Result<(), PluginDispatchError> {
        if let Some(listeners) = self.listeners.get(&event_type) {
            for listener in listeners {
                (listener)(&mut self.instance, payload, ctx)?;
            }
        }
        Ok(())
    }

    fn handle_action(
        &mut self,
        action_id: &ActionId,
        payload: &(dyn Any + Send + Sync),
        ctx: &mut PluginExecutionContext,
    ) -> Result<PluginActionOutcome, PluginDispatchError> {
        // The runner only calls `handle_action` for actions this wrapper owns
        // -- it consults the `ActionId -> plugin index` table built in
        // `ServerRunner::new` from registry metadata, and `KeydoBuilder::build`
        // validates that every plugin action's owner is loaded before
        // constructing the runner. The inner lookup is therefore guaranteed to
        // hit; if it doesn't, the dispatch index is corrupted and we want a
        // panic with a backtrace, not a structured error a caller cannot act on.
        let (_payload_type, handler) = self.action_handlers.get(action_id).unwrap_or_else(|| {
            unreachable!(
                "handle_action called for an action this plugin does not own: {action_id:?}; \
                 this is a KeydoBuilder::build invariant violation"
            )
        });
        (handler)(&mut self.instance, payload, ctx)
    }
}

#[cfg(test)]
mod tests {
    //! End-to-end tests for the plugin-registration path that flows the
    //! owning plugin's `TypeId` into the registry (TODO #6 dispatch index).
    //!
    //! These exercise `PluginRegistrar::register_typed_action` against a
    //! real `ActionRegistryBuilder` and assert that the resulting registry
    //! stores the registrar's plugin type as the action's owner. They are
    //! the linchpin test for the runner's dispatch-index invariant: if this
    //! passes, the runner can map `ActionId -> owner TypeId` reliably.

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
    use crate::keymap::KeymapRegistry;
    use crate::plugin::Plugin;
    use crate::plugin::PluginRegistrar;
    use crate::plugin::context::PluginExecutionContext;

    struct CountingPlugin;
    impl Plugin for CountingPlugin {}

    struct CountingAction;
    impl KeydoAction for CountingAction {
        const ID: &'static str = "test.counting.action";
        const TITLE: &'static str = "Counting Action";
        const DESCRIPTION: &'static str = "Owned by CountingPlugin.";
        const CATEGORY: &'static str = "test";
        type Params = ();
        type Target = PluginTarget<CountingPlugin>;
    }

    // A trivial config so we can build a registrar without the full
    // builder machinery. `register_typed_action` does not read the config;
    // it just needs to exist so the registrar's lifetime parameters check.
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
        let mut registrar =
            PluginRegistrar::<CountingPlugin>::new(&config, builder, &mut keymaps, gutters);
        registrar
            .register_typed_action::<CountingAction, _, _>(
                |_plugin: &mut CountingPlugin,
                 _payload: &(),
                 _ctx: &mut PluginExecutionContext|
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
        // The registry already rejects duplicate action ids; this test pins
        // that behaviour for the plugin-action path so the dispatch index
        // can rely on 1:1 ownership.
        let mut builder = ActionRegistryBuilder::new();
        register_counting_into(&mut builder);

        let result = builder.register_plugin_action::<CountingAction>(
            TypeId::of::<CountingPlugin>(),
            std::any::type_name::<CountingPlugin>(),
        );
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
