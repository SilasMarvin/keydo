pub mod context;
pub mod error;

use std::any::Any;
use std::any::TypeId;
use std::marker::PhantomData;

use ahash::HashMap;

use crate::action::ActionId;
use crate::action::ActionRegistryBuilder;
use crate::action::KeydoAction;
use crate::action::PluginAction;
use crate::action::WidgetActionBinding;
use crate::action::WidgetTargetOf;
use crate::event::KeydoEvent;
use crate::keymap::KeymapRegistry;
use crate::mode::Mode;
use crate::mode::ModeId;
use crate::plugin::context::PluginExecutionContext;
use crate::settings::GlobalSettings;
use crate::tui::widget::WidgetId;
use crate::tui::widget::WidgetInputContext;

pub type PluginResult = anyhow::Result<()>;

/// The core trait that all Plugins must implement.
pub trait Plugin: Sized + Send + Sync + 'static {
    /// Called when the plugin is being initialized.
    /// Use the registrar to subscribe to events, etc...
    fn setup(&mut self, registrar: &mut PluginRegistrar<'_, Self>) -> PluginResult;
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

pub struct TypedActionBinder<'r, 's, P, A: PluginAction> {
    registrar: &'r mut PluginRegistrar<'s, P>,
    _marker: PhantomData<A>,
}

impl<'r, 's, P: Plugin, A: PluginAction> TypedActionBinder<'r, 's, P, A> {
    pub fn call<H, M>(self, handler: H) -> PluginResult
    where
        H: ActionHandler<P, A, M> + 'static,
    {
        self.registrar.register_typed_action::<A, H, M>(handler)
    }
}

pub struct WidgetActionBinder<'r, 's, P, A: KeydoAction>
where
    A::Target: WidgetTargetOf,
{
    registrar: &'r mut PluginRegistrar<'s, P>,
    bindings: Vec<WidgetActionBinding>,
    _marker: PhantomData<A>,
}

impl<'r, 's, P: Plugin, A: KeydoAction> WidgetActionBinder<'r, 's, P, A>
where
    A::Target: WidgetTargetOf,
{
    pub fn in_mode<M>(mut self) -> Self
    where
        M: Mode<Widget = <A::Target as WidgetTargetOf>::Widget>,
        A: crate::action::WidgetActionIn<M>,
    {
        self.bindings.push(WidgetActionBinding {
            mode: ModeId::new(M::ID),
            widget_type: std::any::TypeId::of::<M::Widget>(),
        });
        self
    }

    pub fn call(
        self,
        handler: fn(
            &mut <A::Target as WidgetTargetOf>::Widget,
            WidgetId,
            &A::Params,
            &mut WidgetInputContext<'_>,
        ) -> anyhow::Result<()>,
    ) -> PluginResult {
        if self.bindings.is_empty() {
            anyhow::bail!("Widget action {} must be registered for at least one mode", A::ID);
        }

        let trampoline = crate::action::WidgetActionHandler(std::sync::Arc::new(
            move |widget: &mut dyn crate::tui::widget::KeydoWidget,
                  widget_id: WidgetId,
                  payload: &(dyn Any + Send + Sync),
                  ctx: &mut WidgetInputContext<'_>| {
                let Some(payload) = payload.downcast_ref::<A::Params>() else {
                    return Err(anyhow::anyhow!("Action payload type mismatch for {}", A::ID));
                };
                let widget_any = widget as &mut dyn Any;
                let Some(widget) =
                    widget_any.downcast_mut::<<A::Target as WidgetTargetOf>::Widget>()
                else {
                    return Err(anyhow::anyhow!("Widget type mismatch for {}", A::ID));
                };
                handler(widget, widget_id, payload, ctx)
            },
        ));

        self.registrar.actions.register_widget_action::<A>(trampoline, self.bindings)?;
        Ok(())
    }
}

/// Manages event subscriptions for a specific Plugin type `P`.
pub struct PluginRegistrar<'a, P> {
    settings: &'a GlobalSettings,
    pub(crate) actions: &'a mut ActionRegistryBuilder,
    keymaps: &'a mut KeymapRegistry,
    pub listeners: HashMap<
        TypeId,
        Vec<
            Box<
                dyn Fn(
                        &mut P,
                        &(dyn Any + Send + Sync),
                        &mut PluginExecutionContext,
                    ) -> PluginResult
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
                    ) -> PluginResult
                    + Send
                    + Sync,
            >,
        ),
    >,
}

impl<'a, P: Plugin> PluginRegistrar<'a, P> {
    pub fn new(
        settings: &'a GlobalSettings,
        actions: &'a mut ActionRegistryBuilder,
        keymaps: &'a mut KeymapRegistry,
    ) -> Self {
        Self {
            settings,
            actions,
            keymaps,
            listeners: HashMap::default(),
            action_handlers: HashMap::default(),
        }
    }

    pub fn settings(&self) -> &'a GlobalSettings {
        self.settings
    }

    pub fn keymaps_mut(&mut self) -> &mut KeymapRegistry {
        self.keymaps
    }

    pub fn action<'r, A: PluginAction>(&'r mut self) -> TypedActionBinder<'r, 'a, P, A> {
        TypedActionBinder { registrar: self, _marker: PhantomData }
    }

    pub fn widget_action<'r, A>(&'r mut self) -> WidgetActionBinder<'r, 'a, P, A>
    where
        A: KeydoAction,
        A::Target: WidgetTargetOf,
    {
        WidgetActionBinder { registrar: self, bindings: Vec::new(), _marker: PhantomData }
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
                    handler.call(plugin, payload, ctx)
                } else {
                    tracing::error!("Payload type mismatch for event {:?}", event_type);
                    Ok(())
                }
            },
        );

        self.listeners.entry(event_type).or_default().push(trampoline);
    }

    fn register_typed_action<A, H, M>(&mut self, handler: H) -> PluginResult
    where
        A: PluginAction,
        H: ActionHandler<P, A, M> + 'static,
    {
        self.actions.register_plugin_action::<A>()?;

        let params_type = std::any::TypeId::of::<A::Params>();
        let trampoline = Box::new(
            move |plugin: &mut P,
                  payload: &(dyn Any + Send + Sync),
                  ctx: &mut PluginExecutionContext| {
                let Some(payload) = payload.downcast_ref::<A::Params>() else {
                    return Err(anyhow::anyhow!("Action payload type mismatch for {}", A::ID));
                };
                handler.call(plugin, payload, ctx)
            },
        );

        let prev = self.action_handlers.insert(ActionId::new(A::ID), (params_type, trampoline));
        if prev.is_some() {
            return Err(anyhow::anyhow!("Duplicate action handler for {}", A::ID));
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
    ) -> PluginResult;
}

pub struct StatelessAction;
pub struct StatefulAction;
pub struct StatelessActionWithContext;
pub struct StatefulActionWithContext;

impl<P, A, F> ActionHandler<P, A, StatelessAction> for F
where
    A: KeydoAction,
    F: Fn(&A::Params) -> PluginResult + Send + Sync,
{
    fn call(
        &self,
        _plugin: &mut P,
        payload: &A::Params,
        _ctx: &mut PluginExecutionContext,
    ) -> PluginResult {
        (self)(payload)
    }
}

impl<P, A, F> ActionHandler<P, A, StatefulAction> for F
where
    A: KeydoAction,
    F: Fn(&mut P, &A::Params) -> PluginResult + Send + Sync,
{
    fn call(
        &self,
        plugin: &mut P,
        payload: &A::Params,
        _ctx: &mut PluginExecutionContext,
    ) -> PluginResult {
        (self)(plugin, payload)
    }
}

impl<P, A, F> ActionHandler<P, A, StatelessActionWithContext> for F
where
    A: KeydoAction,
    F: Fn(&A::Params, &mut PluginExecutionContext) -> PluginResult + Send + Sync,
{
    fn call(
        &self,
        _plugin: &mut P,
        payload: &A::Params,
        ctx: &mut PluginExecutionContext,
    ) -> PluginResult {
        (self)(payload, ctx)
    }
}

impl<P, A, F> ActionHandler<P, A, StatefulActionWithContext> for F
where
    A: KeydoAction,
    F: Fn(&mut P, &A::Params, &mut PluginExecutionContext) -> PluginResult + Send + Sync,
{
    fn call(
        &self,
        plugin: &mut P,
        payload: &A::Params,
        ctx: &mut PluginExecutionContext,
    ) -> PluginResult {
        (self)(plugin, payload, ctx)
    }
}

// --- Type Erasure ---

/// A trait object safe interface for the engine to hold plugins.
pub trait RunnablePlugin: Send + Sync + 'static {
    fn handle_event(
        &mut self,
        event_type: TypeId,
        payload: &(dyn Any + Send + Sync),
        ctx: &mut PluginExecutionContext,
    ) -> PluginResult;

    fn handle_action(
        &mut self,
        action_id: &ActionId,
        payload: &(dyn Any + Send + Sync),
        ctx: &mut PluginExecutionContext,
    ) -> anyhow::Result<bool>;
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
                    ) -> PluginResult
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
                    ) -> PluginResult
                    + Send
                    + Sync,
            >,
        ),
    >,
}

impl<P: Plugin> RunnablePlugin for PluginWrapper<P> {
    fn handle_event(
        &mut self,
        event_type: TypeId,
        payload: &(dyn Any + Send + Sync),
        ctx: &mut PluginExecutionContext,
    ) -> PluginResult {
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
    ) -> anyhow::Result<bool> {
        let Some((_payload_type, handler)) = self.action_handlers.get(action_id) else {
            return Ok(false);
        };
        (handler)(&mut self.instance, payload, ctx)?;
        Ok(true)
    }
}
