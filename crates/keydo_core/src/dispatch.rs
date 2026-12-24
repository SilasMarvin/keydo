use std::fmt;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;
use std::time::Duration;
use std::time::Instant;

use crate::action::Action;
use crate::action::invocation::ActionInvocation;
use crate::context::CtxMut;
use crate::context::Global;
use crate::context::InWindow;
use crate::event::AnyEvent;
use crate::event::Event;
use crate::provider::AnyRequest;
use crate::provider::RequestKind;
use crate::settings::SettingChange;
use crate::window::WindowId;

/// What a window asks of the client showing it.
#[derive(Debug, Clone)]
pub enum ClientAction {
    /// Close window `id` and tell its client to exit.
    CloseWindow { id: WindowId },
    /// Write these bytes to the client's terminal, such as an OSC 52 copy.
    WriteTerminal(Vec<u8>),
}

/// A message on its way to the main loop: an event reports what has happened, and the rest ask
/// for something to be done.
#[derive(Debug)]
pub enum DispatchMessage {
    /// To whichever windows it says it is for.
    Event(AnyEvent),
    /// Runs in that window, and dropped once it has closed.
    Action { window_id: WindowId, invocation: ActionInvocation },
    /// Acts on that window, and dropped once it has closed.
    ClientAction { window_id: WindowId, action: ClientAction },
    /// Paint every window again; no handler runs.
    Redraw,
    /// Changes a setting for every window, between handlers.
    Configure(SettingChange),
    /// Its event, sent once it is due unless its [`Timer`] has been cancelled or dropped.
    Later(Delayed),
    /// Core's own work to finish on the loop, such as applying a format; ordered as an event.
    OnLoop(OnLoop),
    /// For the plugin that serves its kind and name; ordered as an event.
    Request(AnyRequest),
}

/// Work core sent itself to finish on the loop, with a label for logs. Only the engine runs it.
pub struct OnLoop {
    label: &'static str,
    run: OnLoopFn,
}

type OnLoopFn = Box<dyn FnOnce(&mut CtxMut<'_, Global>) + Send>;

impl OnLoop {
    pub(crate) fn label(&self) -> &'static str {
        self.label
    }

    pub(crate) fn run(self, ctx: &mut CtxMut<'_, Global>) {
        (self.run)(ctx);
    }
}

impl fmt::Debug for OnLoop {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "OnLoop({})", self.label)
    }
}

/// An event held back until it is due, by [`DispatchBus::dispatch_event_after`].
#[derive(Debug)]
pub struct Delayed {
    due: Instant,
    event: AnyEvent,
    cancelled: Arc<AtomicBool>,
}

impl Delayed {
    pub fn due(&self) -> Instant {
        self.due
    }

    /// The event, unless its timer has been cancelled or dropped by now.
    pub fn into_event(self) -> Option<AnyEvent> {
        (!self.cancelled.load(Ordering::Acquire)).then_some(self.event)
    }
}

/// An event on its way later; dropping it cancels the event.
#[must_use = "dropping a timer cancels its event; detach it to let it fire"]
#[derive(Debug)]
pub struct Timer {
    /// `None` once detached.
    cancelled: Option<Arc<AtomicBool>>,
}

impl Timer {
    /// Cancels the event, as dropping the timer does.
    pub fn cancel(self) {
        drop(self);
    }

    /// Lets the event be handled though nothing holds the timer.
    pub fn detach(mut self) {
        self.cancelled = None;
    }
}

impl Drop for Timer {
    fn drop(&mut self) {
        if let Some(cancelled) = &self.cancelled {
            cancelled.store(true, Ordering::Release);
        }
    }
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
///
/// An event sent with [`Self::dispatch_event_after`] is queued once it is due, behind everything
/// already sent, as if sent then from another thread. Whether its [`Timer`] was cancelled or
/// dropped is checked as the loop comes to handle it, so a cancelled timer never delivers, even
/// one that had come due.
#[derive(Clone)]
pub struct DispatchBus {
    sink: Arc<dyn DispatchSink>,
}

impl DispatchBus {
    pub fn new(sink: Arc<dyn DispatchSink>) -> Self {
        Self { sink }
    }

    /// Dispatches an event to every window's widgets, and once to plugins with no window.
    pub fn dispatch_event<E: Event<Scope = Global>>(&self, payload: E::Payload) {
        self.sink.dispatch(DispatchMessage::Event(AnyEvent::new::<E>(payload)));
    }

    /// Dispatches an event to `window` only; dropped if it has closed by delivery.
    pub fn dispatch_event_in<E: Event<Scope = InWindow>>(
        &self,
        window: WindowId,
        payload: E::Payload,
    ) {
        self.sink.dispatch(DispatchMessage::Event(AnyEvent::new_in::<E>(window, payload)));
    }

    /// [`Self::dispatch_event`] once `delay` has passed, unless the returned timer is dropped
    /// first.
    ///
    /// Timers that come due at the same moment reach the loop in no promised order.
    pub fn dispatch_event_after<E: Event<Scope = Global>>(
        &self,
        delay: Duration,
        payload: E::Payload,
    ) -> Timer {
        self.later(delay, AnyEvent::new::<E>(payload))
    }

    /// [`Self::dispatch_event_in`] once `delay` has passed, unless the returned timer is dropped
    /// first.
    pub fn dispatch_event_in_after<E: Event<Scope = InWindow>>(
        &self,
        window: WindowId,
        delay: Duration,
        payload: E::Payload,
    ) -> Timer {
        self.later(delay, AnyEvent::new_in::<E>(window, payload))
    }

    fn later(&self, delay: Duration, event: AnyEvent) -> Timer {
        let cancelled = Arc::new(AtomicBool::new(false));
        let timer = Timer { cancelled: Some(Arc::clone(&cancelled)) };
        // A delay past what an `Instant` can hold never comes due.
        let Some(due) = Instant::now().checked_add(delay) else { return timer };
        self.sink.dispatch(DispatchMessage::Later(Delayed { due, event, cancelled }));
        timer
    }

    /// Runs `A` with `params` in `window`, dropping it if that window has closed. An action no
    /// plugin registered fails there and reaches the user.
    pub fn dispatch_action_in<A: Action>(&self, window: WindowId, params: impl Into<A::Params>) {
        self.dispatch_invocation_in(window, ActionInvocation::of::<A>(params));
    }

    /// Runs an invocation in `window`, dropping it if that window has closed.
    pub fn dispatch_invocation_in(&self, window_id: WindowId, invocation: ActionInvocation) {
        self.sink.dispatch(DispatchMessage::Action { window_id, invocation });
    }

    /// Acts on a named window, dropping it if that window has closed.
    pub fn dispatch_client_action_in(&self, window_id: WindowId, action: ClientAction) {
        self.sink.dispatch(DispatchMessage::ClientAction { window_id, action });
    }

    /// Repaints every window; no handler runs and nothing settles.
    pub fn redraw(&self) {
        self.sink.dispatch(DispatchMessage::Redraw);
    }

    /// Asks the plugin serving `name` as a `K` to act on `request` and answer through `reply`.
    pub(crate) fn request<K: RequestKind>(
        &self,
        name: Arc<str>,
        request: K::Request,
        reply: K::Reply,
    ) {
        self.sink.dispatch(DispatchMessage::Request(AnyRequest::new::<K>(name, request, reply)));
    }

    /// Runs `run` on the loop, as an event is handled; how an async job hands its result back.
    pub(crate) fn on_loop(
        &self,
        label: &'static str,
        run: impl FnOnce(&mut CtxMut<'_, Global>) + Send + 'static,
    ) {
        self.sink.dispatch(DispatchMessage::OnLoop(OnLoop { label, run: Box::new(run) }));
    }

    /// Changes a setting for every window; a failure reaches the user.
    pub fn configure(&self, change: SettingChange) {
        self.sink.dispatch(DispatchMessage::Configure(change));
    }
}

#[cfg(test)]
mod tests;
