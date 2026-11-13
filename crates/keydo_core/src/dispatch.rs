use std::sync::Arc;

use crate::action::ActionInvocation;
use crate::event::Event;
use crate::event::KeydoEvent;
use crate::server::ServerAction;
use crate::settings::SettingChange;
use crate::window::WindowId;

/// A message on its way to the main loop: an event reports what has happened, and the rest ask
/// for something to be done.
#[derive(Debug)]
pub enum DispatchMessage {
    /// To whichever windows it says it is for.
    Event(Event),
    /// Runs in that window, and dropped once it has closed.
    Action { window_id: WindowId, invocation: ActionInvocation },
    /// Acts on that window, and dropped once it has closed.
    ServerAction { window_id: WindowId, action: ServerAction },
    /// Paint every window again; no handler runs.
    Redraw,
    /// Changes a setting for every window, between handlers.
    Configure(SettingChange),
}

pub trait DispatchSink: Send + Sync {
    fn dispatch(&self, message: DispatchMessage);
}

/// Gets messages onto the main loop from anywhere, including off it.
///
/// Sent from code on the loop, a message is handled after that code returns and before the next
/// queued input. Events are handled in the order sent, all of them before the next action; an
/// action is handled with everything it leads to before the action sent after it. Sent from any
/// other task or thread, including one a handler spawned, a message is queued behind everything
/// already sent. Where the code runs decides, not the bus.
#[derive(Clone)]
pub struct DispatchBus {
    sink: Arc<dyn DispatchSink>,
}

impl DispatchBus {
    pub fn new(sink: Arc<dyn DispatchSink>) -> Self {
        Self { sink }
    }

    /// Dispatches an event, to whichever windows it says it is for.
    pub fn dispatch_event<E: KeydoEvent>(&self, payload: E::Payload)
    where
        E::Payload: Send + Sync + 'static,
    {
        self.sink.dispatch(DispatchMessage::Event(Event::new::<E>(payload)));
    }

    /// Runs an action in a named window, dropping it if that window has closed.
    pub fn dispatch_action_to(&self, window_id: WindowId, invocation: ActionInvocation) {
        self.sink.dispatch(DispatchMessage::Action { window_id, invocation });
    }

    /// Acts on a named window, dropping it if that window has closed.
    pub fn dispatch_server_action_to(&self, window_id: WindowId, action: ServerAction) {
        self.sink.dispatch(DispatchMessage::ServerAction { window_id, action });
    }

    /// Repaints every window; no handler runs and nothing settles.
    pub fn redraw(&self) {
        self.sink.dispatch(DispatchMessage::Redraw);
    }

    /// Changes a setting for every window; a failure reaches the user.
    pub fn configure(&self, change: SettingChange) {
        self.sink.dispatch(DispatchMessage::Configure(change));
    }
}
