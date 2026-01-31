use std::any::Any;
use std::any::TypeId;

pub trait KeydoEvent: Send + Sync + 'static {
    type Payload: Send + Sync + 'static;
}

/// Represents a single, type-erased event instance.
#[derive(Debug)]
pub struct Event {
    pub event_type: TypeId,
    pub event_name: &'static str,
    pub payload: Box<dyn Any + Send + Sync>,
}

impl Event {
    pub fn new<E: KeydoEvent>(payload: E::Payload) -> Self
    where
        E::Payload: Send + Sync + 'static,
    {
        Self {
            event_type: TypeId::of::<E>(),
            event_name: std::any::type_name::<E>(),
            payload: Box::new(payload),
        }
    }
}
