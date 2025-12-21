use std::any::Any;
use std::any::TypeId;

pub trait KeydoEvent: Send + Sync + 'static {
    type Payload: Send + Sync + 'static;
}

/// Represents a single, type-erased event instance.
#[derive(Debug)]
pub struct Event {
    pub event_type: TypeId,
    pub payload: Box<dyn Any + Send + Sync>,
}
