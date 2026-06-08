use std::sync::Arc;

use crate::action::ActionInvocation;
use crate::event::Event;
use crate::event::KeydoEvent;
use crate::keymap::BindingInvocation;
use crate::keymap::PendingKeysSnapshot;
use crate::server::ServerAction;
use crate::window::WindowId;

#[derive(Debug)]
pub enum DispatchMessage {
    Event(Event),
    Action(ActionInvocation),
    Keybind { invocation: BindingInvocation, pending_keys: PendingKeysSnapshot },
    ServerAction(ServerAction),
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

    pub fn dispatch_event<E: KeydoEvent>(&self, payload: E::Payload)
    where
        E::Payload: Send + Sync + 'static,
    {
        self.dispatch(DispatchMessage::Event(Event::new::<E>(payload)));
    }

    pub fn dispatch_action(&self, invocation: ActionInvocation) {
        self.dispatch(DispatchMessage::Action(invocation));
    }

    pub fn dispatch_action_to(&self, window_id: WindowId, invocation: ActionInvocation) {
        self.sink.dispatch(window_id, DispatchMessage::Action(invocation));
    }

    pub fn dispatch_keybind(
        &self,
        invocation: BindingInvocation,
        pending_keys: PendingKeysSnapshot,
    ) {
        self.dispatch(DispatchMessage::Keybind { invocation, pending_keys });
    }

    pub fn dispatch_server_action(&self, action: ServerAction) {
        self.dispatch(DispatchMessage::ServerAction(action));
    }

    fn dispatch(&self, message: DispatchMessage) {
        self.sink.dispatch(self.window_id, message);
    }
}
