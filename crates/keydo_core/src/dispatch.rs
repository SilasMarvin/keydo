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
    /// Paint again. Nothing happened; something on screen just draws differently now.
    ///
    /// This is how an animation gets its frames without pretending to be an event. It runs no
    /// handler and changes no state, so it is also the one thing that does not count as the
    /// editor being busy — a spinner asking for frames must not keep the editor from ever
    /// going quiet.
    Redraw,
}

/// Who a message is for.
///
/// [`Audience::Window`] is a claim that the message is meaningless anywhere else — a keystroke,
/// or a refresh for a widget that lives in that window. It is dropped if the window has gone,
/// which is right: so has the thing it was for.
///
/// [`Audience::Global`] is everything else. A buffer's contents, a server's results, a repository's
/// state: none of it belongs to a window, and none of it should stop arriving because one closed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Audience {
    Window(WindowId),
    Global,
}

pub trait DispatchSink: Send + Sync {
    fn dispatch(&self, audience: Audience, message: DispatchMessage);
}

/// Gets events onto the main loop from anywhere, including off it.
///
/// There is no window in here, so there is nothing to go stale: a background task can hold one
/// for as long as it lives. That is the point of it — a window-bound handle stored in something
/// that outlives windows is the mistake this type exists to make unwriteable.
#[derive(Clone)]
pub struct DispatchBus {
    sink: Arc<dyn DispatchSink>,
}

impl DispatchBus {
    pub fn new(sink: Arc<dyn DispatchSink>) -> Self {
        Self { sink }
    }

    /// Dispatches an event that is not about any one window.
    ///
    /// A [`PerWindow`] event cannot go through here; it needs a [`WindowDispatch`], which only
    /// a handler running inside that window can hand out.
    pub fn dispatch_event<E: KeydoEvent<Scope = Global>>(&self, payload: E::Payload)
    where
        E::Payload: Send + Sync + 'static,
    {
        self.sink.dispatch(Audience::Global, DispatchMessage::Event(Event::new::<E>(payload)));
    }

    /// Runs an action in a named window. The window is named deliberately, and the action is
    /// dropped if it has closed — so this is for the case where you know which window and why.
    pub fn dispatch_action_to(&self, window_id: WindowId, invocation: ActionInvocation) {
        self.sink.dispatch(Audience::Window(window_id), DispatchMessage::Action(invocation));
    }

    pub fn dispatch_server_action_to(&self, window_id: WindowId, action: ServerAction) {
        self.sink.dispatch(Audience::Window(window_id), DispatchMessage::ServerAction(action));
    }

    /// Asks for every window to be painted again.
    ///
    /// For something that draws from state the main loop cannot see changing — an animation
    /// off a timer, most of all. It is not an event: no handler runs, and the editor does not
    /// count as busy for it.
    pub fn redraw(&self) {
        self.sink.dispatch(Audience::Global, DispatchMessage::Redraw);
    }
}

/// A [`DispatchBus`] that also speaks for one window.
///
/// Anything sent through the window half is dropped once that window closes. Hold one only for
/// as long as you are inside that window's handler; to keep a handle past that, keep the
/// [`DispatchBus`] it derefs to.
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

    /// The window-independent half, which is what outlives this window.
    pub fn bus(&self) -> &DispatchBus {
        &self.bus
    }

    /// Dispatches an event about this window: input it received, or a widget it holds.
    pub fn dispatch_event<E: KeydoEvent<Scope = PerWindow>>(&self, payload: E::Payload)
    where
        E::Payload: Send + Sync + 'static,
    {
        self.bus.sink.dispatch(
            Audience::Window(self.window_id),
            DispatchMessage::Event(Event::new::<E>(payload)),
        );
    }

    pub fn dispatch_action(&self, invocation: ActionInvocation) {
        self.bus.dispatch_action_to(self.window_id, invocation);
    }

    pub fn dispatch_action_to(&self, window_id: WindowId, invocation: ActionInvocation) {
        self.bus.dispatch_action_to(window_id, invocation);
    }

    pub fn dispatch_server_action(&self, action: ServerAction) {
        self.bus.dispatch_server_action_to(self.window_id, action);
    }
}
