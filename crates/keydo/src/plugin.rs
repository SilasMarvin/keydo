use std::any::Any;
use std::any::TypeId;
use std::marker::PhantomData;

use ahash::HashMap;
use keydo_core::event::KeydoEvent;

/// Provides access to buffers, etc...
pub struct EventContext {}

/// The core trait that all Plugins must implement.
pub trait Plugin: Sized + Send + Sync + 'static {
    /// Called when the plugin is being initialized.
    /// Use the registrar to subscribe to events, etc...
    fn setup(&mut self, registrar: &mut PluginRegistrar<Self>);
}

/// Helper struct used to chain event registration.
/// Created via `registrar.on::<Event>()`.
pub struct EventBinder<'a, P, E> {
    registrar: &'a mut PluginRegistrar<P>,
    _marker: PhantomData<E>,
}

impl<'a, P: Plugin, E: KeydoEvent> EventBinder<'a, P, E> {
    /// Registers the specific handler for this event.
    ///
    /// The handler can be:
    /// 1. A method on Self: `fn(&mut self, payload: &E::Payload)`
    /// 2. A stateless closure: `|payload: &E::Payload| { ... }`
    pub fn call<H, M>(self, handler: H)
    where
        H: EventHandler<P, E, M> + 'static,
    {
        self.registrar.register_handler::<E, H, M>(handler);
    }
}

/// Manages event subscriptions for a specific Plugin type `P`.
pub struct PluginRegistrar<P> {
    /// Internal map of Event TypeId -> List of Type-Erased Trampolines.
    pub(crate) listeners:
        HashMap<TypeId, Vec<Box<dyn Fn(&mut P, &(dyn Any + Send + Sync)) + Send + Sync>>>,
}

impl<P: Plugin> PluginRegistrar<P> {
    pub fn new() -> Self {
        Self { listeners: HashMap::default() }
    }

    /// Selects an event type to listen for.
    ///
    /// # Example
    /// ```ignore
    /// registrar.on::<OpenedBuffer>().with(Self::on_buffer_opened);
    /// ```
    pub fn on<'a, E: KeydoEvent>(&'a mut self) -> EventBinder<'a, P, E> {
        EventBinder { registrar: self, _marker: PhantomData }
    }

    /// Internal helper to register the actual handler logic.
    fn register_handler<E, H, M>(&mut self, handler: H)
    where
        E: KeydoEvent,
        H: EventHandler<P, E, M> + 'static,
    {
        let event_type = TypeId::of::<E>();

        // The "Trampoline":
        // 1. Accepts generic `dyn Any` from the engine.
        // 2. Downcasts it to the concrete `E::Payload`.
        // 3. Calls the user's strongly-typed handler.
        let trampoline = Box::new(move |plugin: &mut P, any_payload: &(dyn Any + Send + Sync)| {
            if let Some(payload) = any_payload.downcast_ref::<E::Payload>() {
                handler.call(plugin, payload);
            } else {
                tracing::error!("Payload type mismatch for event {:?}", event_type);
            }
        });

        self.listeners.entry(event_type).or_default().push(trampoline);
    }
}

// --- Handler Traits ---
// These traits exist solely to normalize different function signatures
// (stateless vs stateful) into a single call signature.

pub trait EventHandler<P, E: KeydoEvent, M>: Send + Sync {
    fn call(&self, plugin: &mut P, payload: &E::Payload);
}

// Markers to disambiguate trait implementations
pub struct StatelessMarker;
pub struct StatefulMarker;

// Implementation for stateless closures: fn(&Payload)
impl<P, E, F> EventHandler<P, E, StatelessMarker> for F
where
    E: KeydoEvent,
    F: Fn(&E::Payload) + Send + Sync,
{
    fn call(&self, _plugin: &mut P, payload: &E::Payload) {
        (self)(payload);
    }
}

// Implementation for stateful methods: fn(&mut P, &Payload)
impl<P, E, F> EventHandler<P, E, StatefulMarker> for F
where
    E: KeydoEvent,
    F: Fn(&mut P, &E::Payload) + Send + Sync,
{
    fn call(&self, plugin: &mut P, payload: &E::Payload) {
        (self)(plugin, payload);
    }
}

// --- Type Erasure ---

/// A trait object safe interface for the engine to hold plugins.
pub trait RunnablePlugin: Send + Sync + 'static {
    fn handle_event(&mut self, event_type: TypeId, payload: &(dyn Any + Send + Sync));
}

/// Wraps a concrete plugin instance and its listeners.
/// This bridges the typed world (P) and the type-erased world (Keydo Engine).
pub struct PluginWrapper<P: Plugin> {
    pub instance: P,
    pub listeners:
        HashMap<TypeId, Vec<Box<dyn Fn(&mut P, &(dyn Any + Send + Sync)) + Send + Sync>>>,
}

impl<P: Plugin> RunnablePlugin for PluginWrapper<P> {
    fn handle_event(&mut self, event_type: TypeId, payload: &(dyn Any + Send + Sync)) {
        if let Some(listeners) = self.listeners.get(&event_type) {
            for listener in listeners {
                (listener)(&mut self.instance, payload);
            }
        }
    }
}
