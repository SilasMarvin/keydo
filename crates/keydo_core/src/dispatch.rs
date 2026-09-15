use std::sync::Arc;

use crate::action::ActionInvocation;
use crate::event::Event;
use crate::event::Global;
use crate::event::KeydoEvent;
use crate::event::PerWindow;
use crate::server::ServerAction;
use crate::window::WindowId;

#[derive(Debug)]
pub enum DispatchMessage {
    Event(Event),
    Action(ActionInvocation),
    ServerAction(ServerAction),
    /// Paint again. No handler runs, so the editor does not count as busy for it.
    Redraw,
}

/// Who a message is for. A message addressed to a window is dropped once that window closes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Audience {
    Window(WindowId),
    Global,
}

pub trait DispatchSink: Send + Sync {
    fn dispatch(&self, audience: Audience, message: DispatchMessage);
}

/// Gets messages onto the main loop from anywhere, including off it. Names no window, so a
/// background task can hold one for as long as it lives.
#[derive(Clone)]
pub struct DispatchBus {
    sink: Arc<dyn DispatchSink>,
}

impl DispatchBus {
    pub fn new(sink: Arc<dyn DispatchSink>) -> Self {
        Self { sink }
    }

    /// Dispatches an event that is not about any one window. A [`PerWindow`] event needs a
    /// [`WindowDispatch`] instead.
    pub fn dispatch_event<E: KeydoEvent<Scope = Global>>(&self, payload: E::Payload)
    where
        E::Payload: Send + Sync + 'static,
    {
        self.sink.dispatch(Audience::Global, DispatchMessage::Event(Event::new::<E>(payload)));
    }

    /// Runs an action in a named window, dropping it if that window has closed.
    pub fn dispatch_action_to(&self, window_id: WindowId, invocation: ActionInvocation) {
        self.sink.dispatch(Audience::Window(window_id), DispatchMessage::Action(invocation));
    }

    fn dispatch_server_action_to(&self, window_id: WindowId, action: ServerAction) {
        self.sink.dispatch(Audience::Window(window_id), DispatchMessage::ServerAction(action));
    }

    fn dispatch_event_to<E: KeydoEvent>(&self, window_id: WindowId, payload: E::Payload)
    where
        E::Payload: Send + Sync + 'static,
    {
        self.sink.dispatch(
            Audience::Window(window_id),
            DispatchMessage::Event(Event::new::<E>(payload)),
        );
    }

    /// Repaints every window, for something drawing from state the main loop cannot see change —
    /// an animation off a timer. No handler runs, and the editor does not count as busy for it.
    pub fn redraw(&self) {
        self.sink.dispatch(Audience::Global, DispatchMessage::Redraw);
    }
}

/// A [`DispatchBus`] that also speaks for one window.
///
/// Anything sent through the window half is dropped once that window closes, so do not hold one
/// past that window's handler; keep the [`DispatchBus`] from [`bus`](Self::bus) instead.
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
