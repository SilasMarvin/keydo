use std::any::Any;
use std::any::TypeId;

pub trait KeydoEvent: Send + Sync + 'static {
    type Payload: Send + Sync + 'static;
}

/// Represents a single, type-erased event instance.
pub struct Event {
    pub event_type: TypeId,
    pub payload: Box<dyn Any + Send + Sync>,
}

/// A context for collecting events generated during an action.
/// This is passed to state-mutating functions.
#[derive(Default)]
pub struct ActionContext {
    events: Vec<Event>,
}

impl ActionContext {
    pub fn new() -> Self {
        Self::default()
    }

    /// Records that an event has occurred.
    pub fn fire<E: KeydoEvent>(&mut self, payload: E::Payload)
    where
        E::Payload: Send + Sync + 'static,
    {
        self.events.push(Event { event_type: TypeId::of::<E>(), payload: Box::new(payload) });
    }

    /// Drains the collected events.
    pub fn drain_events(&mut self) -> impl Iterator<Item = Event> {
        self.events.drain(..)
    }
}
