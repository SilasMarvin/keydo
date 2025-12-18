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

/// A queue for collecting events generated during an action.
/// Naming mirrors `ActionQueue` for consistency.
#[derive(Default)]
pub struct EventQueue {
    queue: std::collections::VecDeque<Event>,
}

impl EventQueue {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn len(&self) -> usize {
        self.queue.len()
    }

    pub fn is_empty(&self) -> bool {
        self.queue.is_empty()
    }

    /// Enqueue a type-erased event.
    pub fn push(&mut self, event: Event) {
        self.queue.push_back(event);
    }

    /// Records that an event has occurred, erasing its type.
    pub fn fire<E: KeydoEvent>(&mut self, payload: E::Payload)
    where
        E::Payload: Send + Sync + 'static,
    {
        self.push(Event { event_type: TypeId::of::<E>(), payload: Box::new(payload) });
    }

    pub fn pop(&mut self) -> Option<Event> {
        self.queue.pop_front()
    }

    /// Drains the collected events.
    pub fn drain_iter(&mut self) -> impl Iterator<Item = Event> + '_ {
        self.queue.drain(..)
    }

    pub fn into_queue(self) -> std::collections::VecDeque<Event> {
        self.queue
    }
}
