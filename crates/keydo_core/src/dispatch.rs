use std::sync::Arc;

use crate::action::ActionInvocation;
use crate::event::Event;
use crate::event::KeydoEvent;
use crate::window::WindowId;

#[derive(Debug)]
pub enum DispatchMessage {
    Event(Event),
    Action(ActionInvocation),
}

pub trait DispatchSink: Send + Sync {
    fn dispatch(&self, window_id: WindowId, message: DispatchMessage);
}

#[derive(Clone)]
pub struct DispatchBus {
    window_id: WindowId,
    sink: Arc<dyn DispatchSink>,
}

impl DispatchBus {
    pub fn new(window_id: WindowId, sink: Arc<dyn DispatchSink>) -> Self {
        Self { window_id, sink }
    }

    pub fn window_id(&self) -> WindowId {
        self.window_id
    }

    pub fn fire<E: KeydoEvent>(&self, payload: E::Payload)
    where
        E::Payload: Send + Sync + 'static,
    {
        self.dispatch(DispatchMessage::Event(Event {
            event_type: std::any::TypeId::of::<E>(),
            payload: Box::new(payload),
        }));
    }

    pub fn send_action(&self, invocation: ActionInvocation) {
        self.dispatch(DispatchMessage::Action(invocation));
    }

    pub fn send_event(&self, event: Event) {
        self.dispatch(DispatchMessage::Event(event));
    }

    fn dispatch(&self, message: DispatchMessage) {
        self.sink.dispatch(self.window_id, message);
    }
}
