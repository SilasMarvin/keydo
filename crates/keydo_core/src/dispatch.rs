use std::sync::Arc;

use crate::action::ActionInvocation;
use crate::event::Event;
use crate::event::Global;
use crate::event::KeydoEvent;
use crate::event::PerWindow;
use crate::server::ServerAction;
use crate::window::WindowId;

/// A message on its way to the main loop, which names its audience by its shape.
#[derive(Debug)]
pub enum DispatchMessage {
    /// About no one window: every plugin handler runs once, and every window's widgets see it.
    /// An event and nothing else — an action and a server action both act on a window.
    Global(Event),
    /// For one window, and dropped once that window closes.
    Window { window_id: WindowId, message: WindowMessage },
    /// Paint every window again. Addressed to nobody: no handler runs.
    Redraw,
}

#[derive(Debug)]
pub enum WindowMessage {
    Event(Event),
    Action(ActionInvocation),
    ServerAction(ServerAction),
}

pub trait DispatchSink: Send + Sync {
    fn dispatch(&self, message: DispatchMessage);
}

/// Gets messages onto the main loop from anywhere, including off it. Names no window.
#[derive(Clone)]
pub struct DispatchBus {
    sink: Arc<dyn DispatchSink>,
}

impl DispatchBus {
    pub fn new(sink: Arc<dyn DispatchSink>) -> Self {
        Self { sink }
    }

    /// Dispatches an event that is not about any one window.
    pub fn dispatch_event<E: KeydoEvent<Scope = Global>>(&self, payload: E::Payload)
    where
        E::Payload: Send + Sync + 'static,
    {
        self.sink.dispatch(DispatchMessage::Global(Event::new::<E>(payload)));
    }

    /// Runs an action in a named window, dropping it if that window has closed.
    pub fn dispatch_action_to(&self, window_id: WindowId, invocation: ActionInvocation) {
        self.to_window(window_id, WindowMessage::Action(invocation));
    }

    /// Acts on a named window, dropping it if that window has closed.
    pub fn dispatch_server_action_to(&self, window_id: WindowId, action: ServerAction) {
        self.to_window(window_id, WindowMessage::ServerAction(action));
    }

    fn dispatch_event_to<E: KeydoEvent>(&self, window_id: WindowId, payload: E::Payload)
    where
        E::Payload: Send + Sync + 'static,
    {
        self.to_window(window_id, WindowMessage::Event(Event::new::<E>(payload)));
    }

    fn to_window(&self, window_id: WindowId, message: WindowMessage) {
        self.sink.dispatch(DispatchMessage::Window { window_id, message });
    }

    /// Repaints every window, for something drawing from state the main loop cannot see
    /// change. No handler runs.
    pub fn redraw(&self) {
        self.sink.dispatch(DispatchMessage::Redraw);
    }
}

/// A [`DispatchBus`] that also speaks for one window.
///
/// Anything sent through the window half is dropped once that window closes; for anything
/// longer-lived keep the [`DispatchBus`] from [`bus`](Self::bus).
#[derive(Clone)]
pub struct WindowDispatch {
    window_id: WindowId,
    bus: DispatchBus,
}

impl WindowDispatch {
    pub fn new(window_id: WindowId, sink: Arc<dyn DispatchSink>) -> Self {
        Self { window_id, bus: DispatchBus::new(sink) }
    }

    pub fn window_id(&self) -> WindowId {
        self.window_id
    }

    /// The window-independent half, which outlives this window.
    pub fn bus(&self) -> &DispatchBus {
        &self.bus
    }

    /// Dispatches an event about this window: input it received, or a widget it holds.
    pub fn dispatch_event<E: KeydoEvent<Scope = PerWindow>>(&self, payload: E::Payload)
    where
        E::Payload: Send + Sync + 'static,
    {
        self.bus.dispatch_event_to::<E>(self.window_id, payload);
    }

    pub fn dispatch_action(&self, invocation: ActionInvocation) {
        self.bus.dispatch_action_to(self.window_id, invocation);
    }

    pub fn dispatch_server_action(&self, action: ServerAction) {
        self.bus.dispatch_server_action_to(self.window_id, action);
    }
}
