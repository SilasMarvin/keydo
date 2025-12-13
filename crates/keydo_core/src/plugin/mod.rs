pub mod context;
pub mod error;

use std::any::Any;
use std::any::TypeId;
use std::marker::PhantomData;

use ahash::HashMap;

use crate::event::KeydoEvent;
use crate::plugin::context::PluginContext;
use crate::settings::GlobalSettings;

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
    /// 3. `fn(payload: &E::Payload, ctx: &mut PluginContext)`
    /// 4. `fn(plugin: &mut P, payload: &E::Payload, ctx: &mut PluginContext)`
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
    settings: &'a GlobalSettings,
    pub listeners: HashMap<
        TypeId,
        Vec<
            Box<
                dyn Fn(&mut P, &(dyn Any + Send + Sync), &mut PluginContext) -> PluginResult
                    + Send
                    + Sync,
            >,
        >,
    >,
}

impl<'a, P: Plugin> PluginRegistrar<'a, P> {
    pub fn new(settings: &'a GlobalSettings) -> Self {
        Self { settings, listeners: HashMap::default() }
    }

    pub fn settings(&self) -> &'a GlobalSettings {
        self.settings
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
        // 3. Passes it along with the `PluginContext` to the user's strongly-typed handler.
        let trampoline = Box::new(
            move |plugin: &mut P,
                  any_payload: &(dyn Any + Send + Sync),
                  ctx: &mut PluginContext| {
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
}

// --- Handler Traits & Markers ---
// These traits and markers normalize different function signatures
// (stateless/stateful, with/without context) into a single `call` signature.

pub trait EventHandler<P, E: KeydoEvent, M>: Send + Sync {
    fn call(&self, plugin: &mut P, payload: &E::Payload, ctx: &mut PluginContext) -> PluginResult;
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
        _ctx: &mut PluginContext,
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
    fn call(&self, plugin: &mut P, payload: &E::Payload, _ctx: &mut PluginContext) -> PluginResult {
        (self)(plugin, payload)
    }
}

// Impl for: fn(&Payload, &mut PluginContext)
impl<P, E, F> EventHandler<P, E, StatelessWithContext> for F
where
    E: KeydoEvent,
    F: Fn(&E::Payload, &mut PluginContext) -> PluginResult + Send + Sync,
{
    fn call(&self, _plugin: &mut P, payload: &E::Payload, ctx: &mut PluginContext) -> PluginResult {
        (self)(payload, ctx)
    }
}

// Impl for: fn(&mut P, &Payload, &mut PluginContext)
impl<P, E, F> EventHandler<P, E, StatefulWithContext> for F
where
    E: KeydoEvent,
    F: Fn(&mut P, &E::Payload, &mut PluginContext) -> PluginResult + Send + Sync,
{
    fn call(&self, plugin: &mut P, payload: &E::Payload, ctx: &mut PluginContext) -> PluginResult {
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
        ctx: &mut PluginContext,
    ) -> PluginResult;
}

/// Wraps a concrete plugin instance and its listeners.
/// This bridges the typed world (P) and the type-erased world (Keydo Engine).
pub struct PluginWrapper<P: Plugin> {
    pub instance: P,
    pub listeners: HashMap<
        TypeId,
        Vec<
            Box<
                dyn Fn(&mut P, &(dyn Any + Send + Sync), &mut PluginContext) -> PluginResult
                    + Send
                    + Sync,
            >,
        >,
    >,
}

impl<P: Plugin> RunnablePlugin for PluginWrapper<P> {
    fn handle_event(
        &mut self,
        event_type: TypeId,
        payload: &(dyn Any + Send + Sync),
        ctx: &mut PluginContext,
    ) -> PluginResult {
        if let Some(listeners) = self.listeners.get(&event_type) {
            for listener in listeners {
                (listener)(&mut self.instance, payload, ctx)?;
            }
        }
        Ok(())
    }
}
