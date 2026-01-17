use std::sync::Arc;

use crate::action::ActionInvocation;
use crate::event::Event;
use crate::event::KeydoEvent;
use crate::mode::ModeId;
use crate::window::WindowControl;
use crate::window::WindowId;

#[derive(Debug)]
pub enum DispatchMessage {
    Event(Event),
    Action(ActionInvocation),
    WindowControl(WindowControl),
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

    pub fn request_exit_on_mode_change_from(&self, mode: ModeId) {
        self.dispatch(DispatchMessage::WindowControl(WindowControl::ExitOnModeChangeFrom(mode)));
    }

    pub fn request_close_window(&self) {
        self.dispatch(DispatchMessage::WindowControl(WindowControl::CloseWindow));
    }

    fn dispatch(&self, message: DispatchMessage) {
        self.sink.dispatch(self.window_id, message);
    }
}
