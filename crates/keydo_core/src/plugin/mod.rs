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
use ahash::HashMapExt;
use snafu::Location;
use snafu::ResultExt;
use snafu::Snafu;
use snafu::location;

use crate::action::ActionId;
use crate::action::ActionKind;
use crate::action::ActionRegistry;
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
        // `P` is the registrar's plugin type, so the owner TypeId/name are known statically.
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
    /// Returns `TypeId::of::<P>()` for the wrapped plugin type `P`.
    fn type_id(&self) -> TypeId;

    fn handle_event(
        &mut self,
        event_type: TypeId,
        payload: &(dyn Any + Send + Sync),
        ctx: &mut PluginExecutionContext,
    ) -> Result<(), PluginDispatchError>;

    /// The runner only ever calls this with an action id the wrapper owns.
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
        let (_payload_type, handler) = self.action_handlers.get(action_id).unwrap_or_else(|| {
            unreachable!(
                "handle_action called for an action this plugin does not own: {action_id:?}; \
                 this is a KeydoBuilder::build invariant violation"
            )
        });
        (handler)(&mut self.instance, payload, ctx)
    }
}

/// One offending entry returned by [`PluginRegistry::new`] when a registered
/// `ActionKind::Plugin` action's owner plugin isn't in the loaded set.
#[derive(Debug, Clone)]
pub struct MissingPluginOwner {
    pub action_id: ActionId,
    pub type_id: TypeId,
    pub owner_name: &'static str,
}

/// The set of loaded plugins paired with a dispatch table that resolves every
/// registered `ActionKind::Plugin` action to its owner plugin slot.
///
/// # Invariants
///
/// - For every [`ActionId`] returned by [`PluginRegistry::dispatch`], `plugins()[idx].type_id()`
///   matches the registered [`ActionKind::Plugin::owner`] for that action.
/// - There is no entry in `dispatch` whose `ActionId` resolves to a `ActionKind::Widget` action;
///   widget actions are routed through `ActionRegistry`, not through this table.
///
/// The invariant is established by [`PluginRegistry::new`], which is the
/// only public constructor. Once constructed, dispatching a
/// `ActionKind::Plugin` action is infallible: callers that have pattern-matched
/// on [`ActionKind::Plugin`] for the registered action may safely
/// `.unwrap()` the result of [`PluginRegistry::dispatch`].
///
/// [`ActionKind::Plugin`]: crate::action::ActionKind::Plugin
/// [`ActionKind::Plugin::owner`]: crate::action::ActionKind::Plugin::owner
pub struct PluginRegistry {
    plugins: Vec<Box<dyn RunnablePlugin>>,
    action_to_plugin: HashMap<ActionId, usize>,
}

impl PluginRegistry {
    /// Validate that every registered `ActionKind::Plugin` action's owner
    /// plugin is present in `plugins` and build the dispatch table in a single
    /// pass.
    ///
    /// # Errors
    ///
    /// Returns one [`MissingPluginOwner`] per offending action, in the order
    /// returned by [`ActionRegistry::actions`]. The list is non-empty exactly
    /// when at least one plugin action's owner plugin is missing.
    pub fn new(
        plugins: Vec<Box<dyn RunnablePlugin>>,
        actions: &ActionRegistry,
    ) -> Result<Self, Vec<MissingPluginOwner>> {
        // Build a TypeId → slot map. Duplicate TypeIds are rejected upstream
        // by `KeydoBuilder::add_plugin` so collapsing via `insert` is safe.
        let mut type_id_to_index: HashMap<TypeId, usize> = HashMap::with_capacity(plugins.len());
        for (idx, plugin) in plugins.iter().enumerate() {
            // UFCS: `<Box<_>>::type_id` exists and returns the type id of the
            // box itself, which isn't what we want here.
            type_id_to_index.insert(RunnablePlugin::type_id(&**plugin), idx);
        }

        let mut action_to_plugin: HashMap<ActionId, usize> = HashMap::new();
        let mut missing: Vec<MissingPluginOwner> = Vec::new();

        for registered in actions.actions() {
            let ActionKind::Plugin { owner, owner_name } = &registered.kind else { continue };
            match type_id_to_index.get(owner).copied() {
                Some(idx) => {
                    action_to_plugin.insert(registered.id, idx);
                }
                None => missing.push(MissingPluginOwner {
                    action_id: registered.id,
                    type_id: *owner,
                    owner_name,
                }),
            }
        }

        if missing.is_empty() { Ok(Self { plugins, action_to_plugin }) } else { Err(missing) }
    }

    /// Borrow the loaded plugins.
    pub fn plugins(&self) -> &[Box<dyn RunnablePlugin>] {
        &self.plugins
    }

    /// Mutably borrow the loaded plugins. Mutating `plugins` does not update
    /// the dispatch table; consumers that mutate the slice are responsible
    /// for keeping `dispatch` consistent. The intended use is shared
    /// `&mut`-style dispatch by index, not reorder/insert.
    pub fn plugins_mut(&mut self) -> &mut [Box<dyn RunnablePlugin>] {
        &mut self.plugins
    }

    /// Returns the index of the plugin that owns `action`, or `None` if
    /// `action` is not registered as `ActionKind::Plugin`.
    ///
    /// When the caller has already matched the registered action's
    /// [`ActionKind::Plugin`] variant, the result is `Some(_)` by the
    /// [`PluginRegistry`] invariant; `.unwrap()` is then safe.
    ///
    /// [`ActionKind::Plugin`]: crate::action::ActionKind::Plugin
    pub fn dispatch(&self, action: ActionId) -> Option<usize> {
        self.action_to_plugin.get(&action).copied()
    }

    /// Number of loaded plugins.
    pub fn len(&self) -> usize {
        self.plugins.len()
    }

    /// True if no plugins are loaded.
    pub fn is_empty(&self) -> bool {
        self.plugins.is_empty()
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

    // -- PluginRegistry --------------------------------------------------

    use std::any::Any;

    use crate::action::WidgetActionBinding;
    use crate::action::WidgetActionHandler;
    use crate::plugin::PluginDispatchError;
    use crate::plugin::PluginRegistry;
    use crate::plugin::RunnablePlugin;
    use crate::tui::widget;

    /// Only `type_id()` and basic dispatch shapes are exercised by these
    /// tests; `handle_event`/`handle_action` always succeed.
    struct FakePlugin;

    impl Plugin for FakePlugin {}

    impl RunnablePlugin for FakePlugin {
        fn type_id(&self) -> TypeId {
            TypeId::of::<FakePlugin>()
        }

        fn handle_event(
            &mut self,
            _event_type: TypeId,
            _payload: &(dyn Any + Send + Sync),
            _ctx: &mut PluginExecutionContext,
        ) -> Result<(), PluginDispatchError> {
            Ok(())
        }

        fn handle_action(
            &mut self,
            _action_id: &ActionId,
            _payload: &(dyn Any + Send + Sync),
            _ctx: &mut PluginExecutionContext,
        ) -> Result<PluginActionOutcome, PluginDispatchError> {
            Ok(PluginActionOutcome::Done)
        }
    }

    /// Second mock plugin, used to verify routing respects slot order.
    struct OtherFakePlugin;

    impl Plugin for OtherFakePlugin {}

    impl RunnablePlugin for OtherFakePlugin {
        fn type_id(&self) -> TypeId {
            TypeId::of::<OtherFakePlugin>()
        }

        fn handle_event(
            &mut self,
            _event_type: TypeId,
            _payload: &(dyn Any + Send + Sync),
            _ctx: &mut PluginExecutionContext,
        ) -> Result<(), PluginDispatchError> {
            Ok(())
        }

        fn handle_action(
            &mut self,
            _action_id: &ActionId,
            _payload: &(dyn Any + Send + Sync),
            _ctx: &mut PluginExecutionContext,
        ) -> Result<PluginActionOutcome, PluginDispatchError> {
            Ok(PluginActionOutcome::Done)
        }
    }

    struct FakePluginAction;
    impl KeydoAction for FakePluginAction {
        const ID: &'static str = "test.fake.action";
        const TITLE: &'static str = "Fake Plugin Action";
        const DESCRIPTION: &'static str = "Owned by FakePlugin.";
        const CATEGORY: &'static str = "test";
        type Params = ();
        type Target = PluginTarget<FakePlugin>;
    }

    struct OtherFakePluginAction;
    impl KeydoAction for OtherFakePluginAction {
        const ID: &'static str = "test.other.action";
        const TITLE: &'static str = "Other Fake Plugin Action";
        const DESCRIPTION: &'static str = "Owned by OtherFakePlugin.";
        const CATEGORY: &'static str = "test";
        type Params = ();
        type Target = PluginTarget<OtherFakePlugin>;
    }

    fn plugins_x_then_y() -> Vec<Box<dyn RunnablePlugin>> {
        vec![Box::new(FakePlugin), Box::new(OtherFakePlugin)]
    }

    fn plugins_y_then_x() -> Vec<Box<dyn RunnablePlugin>> {
        vec![Box::new(OtherFakePlugin), Box::new(FakePlugin)]
    }

    fn registry_with_two_plugin_actions() -> ActionRegistry {
        let mut builder = ActionRegistryBuilder::new();
        builder
            .register_plugin_action::<FakePluginAction>(
                TypeId::of::<FakePlugin>(),
                std::any::type_name::<FakePlugin>(),
            )
            .expect("fake action registers");
        builder
            .register_plugin_action::<OtherFakePluginAction>(
                TypeId::of::<OtherFakePlugin>(),
                std::any::type_name::<OtherFakePlugin>(),
            )
            .expect("other action registers");
        builder.finish().expect("registry builds")
    }

    #[test]
    fn plugin_registry_routes_each_action_to_its_owner() {
        let registry = registry_with_two_plugin_actions();
        let plugins = plugins_x_then_y();

        let plugin_registry = PluginRegistry::new(plugins, &registry).expect("owners are loaded");

        assert_eq!(
            plugin_registry.dispatch(ActionId::new("test.fake.action")),
            Some(0),
            "test.fake.action should route to plugin slot 0 (FakePlugin)",
        );
        assert_eq!(
            plugin_registry.dispatch(ActionId::new("test.other.action")),
            Some(1),
            "test.other.action should route to plugin slot 1 (OtherFakePlugin)",
        );
        assert_eq!(plugin_registry.len(), 2);
    }

    #[test]
    fn plugin_registry_dispatch_indices_track_plugin_list_order() {
        let registry = registry_with_two_plugin_actions();
        let plugins = plugins_y_then_x();

        let plugin_registry = PluginRegistry::new(plugins, &registry).expect("owners are loaded");

        assert_eq!(
            plugin_registry.dispatch(ActionId::new("test.fake.action")),
            Some(1),
            "FakePlugin is at slot 1 of `plugins`",
        );
        assert_eq!(
            plugin_registry.dispatch(ActionId::new("test.other.action")),
            Some(0),
            "OtherFakePlugin is at slot 0 of `plugins`",
        );
    }

    #[test]
    fn plugin_registry_ignores_widget_actions() {
        struct DummyWidget;
        impl widget::Renderable for DummyWidget {
            fn render(
                &mut self,
                _area: ratatui::layout::Rect,
                _buf: &mut ratatui::buffer::Buffer,
                _ctx: &widget::RenderContext,
            ) {
            }
            fn as_any(&self) -> &dyn std::any::Any {
                self
            }
            fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
                self
            }
        }
        impl widget::Focusable for DummyWidget {}

        struct WidgetAction;
        impl KeydoAction for WidgetAction {
            const ID: &'static str = "test.widget.action";
            const TITLE: &'static str = "Widget Action";
            const DESCRIPTION: &'static str = "Owned by a widget, not a plugin.";
            const CATEGORY: &'static str = "test";
            type Params = ();
            type Target = crate::action::WidgetTarget<DummyWidget>;
        }

        let handler = WidgetActionHandler(Arc::new(|_, _, _, _| {
            Ok(crate::action::ErasedWidgetActionOutcome::Done)
        }));
        let mut builder = ActionRegistryBuilder::new();
        builder
            .register_plugin_action::<FakePluginAction>(
                TypeId::of::<FakePlugin>(),
                std::any::type_name::<FakePlugin>(),
            )
            .expect("fake action registers");
        builder
            .register_widget_action::<WidgetAction>(
                handler,
                vec![WidgetActionBinding { widget_type: TypeId::of::<DummyWidget>(), mode: None }],
            )
            .expect("widget action registers");
        let registry = builder.finish().expect("registry builds");

        let plugins: Vec<Box<dyn RunnablePlugin>> = vec![Box::new(FakePlugin)];
        let plugin_registry = PluginRegistry::new(plugins, &registry).expect("owners are loaded");

        assert_eq!(plugin_registry.dispatch(ActionId::new("test.fake.action")), Some(0),);
        assert_eq!(
            plugin_registry.dispatch(ActionId::new("test.widget.action")),
            None,
            "widget actions must not be present in the plugin dispatch table",
        );
    }

    #[test]
    fn plugin_registry_reports_missing_owners() {
        let registry = registry_with_two_plugin_actions();
        let plugins: Vec<Box<dyn RunnablePlugin>> = vec![Box::new(FakePlugin)];

        let missing = match PluginRegistry::new(plugins, &registry) {
            Ok(_) => panic!("OtherFakePlugin's action should have no loaded owner"),
            Err(missing) => missing,
        };

        assert_eq!(missing.len(), 1, "exactly one offending action should be reported",);
        assert_eq!(
            missing[0].action_id,
            ActionId::new("test.other.action"),
            "the unloaded plugin's action is the offender",
        );
        assert_eq!(missing[0].type_id, TypeId::of::<OtherFakePlugin>());
        assert!(
            missing[0].owner_name.contains("OtherFakePlugin"),
            "owner_name should include the missing owner's type name, got {:?}",
            missing[0].owner_name,
        );
    }

    #[test]
    fn plugin_registry_succeeds_when_no_plugin_actions_or_owners() {
        let builder = ActionRegistryBuilder::new();
        let registry = builder.finish().expect("empty registry builds");
        let plugins: Vec<Box<dyn RunnablePlugin>> = vec![];

        let plugin_registry =
            PluginRegistry::new(plugins, &registry).expect("empty inputs validate");

        assert!(plugin_registry.is_empty());
        assert!(plugin_registry.dispatch(ActionId::new("any.action")).is_none());
    }
}
