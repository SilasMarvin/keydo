use std::sync::Arc;

use crate::action::ActionInvocation;
use crate::event::Event;
use crate::event::KeydoEvent;
use crate::server::ServerAction;
use crate::settings::Setting;
use crate::settings::SettingEdit;
use crate::window::WindowId;

/// A message on its way to the main loop.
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
    Configure { setting: &'static Setting, edit: SettingEdit },
}

pub trait DispatchSink: Send + Sync {
    fn dispatch(&self, message: DispatchMessage);
}

/// Gets messages onto the main loop from anywhere, including off it.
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

    /// Repaints every window; no handler runs.
    pub fn redraw(&self) {
        self.sink.dispatch(DispatchMessage::Redraw);
    }

    /// Changes a setting before the next message is handled; a failure reaches the user as a
    /// [`crate::notification::UserNotification`].
    pub fn configure(&self, setting: &'static Setting, edit: SettingEdit) {
        self.sink.dispatch(DispatchMessage::Configure { setting, edit });
    }
}
