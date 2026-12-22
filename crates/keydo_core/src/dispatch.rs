use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;
use std::time::Duration;
use std::time::Instant;

use crate::action::Action;
use crate::action::invocation::ActionInvocation;
use crate::context::Global;
use crate::context::InWindow;
use crate::event::AnyEvent;
use crate::event::Event;
use crate::notification::Notification;
use crate::notification::UserNotification;
use crate::server::ServerAction;
use crate::settings::SettingChange;
use crate::window::WindowId;

/// A message on its way to the main loop: an event reports what has happened, and the rest ask
/// for something to be done.
#[derive(Debug)]
pub enum DispatchMessage {
    /// To whichever windows it says it is for.
    Event(AnyEvent),
    /// Runs in that window, and dropped once it has closed.
    Action { window_id: WindowId, invocation: ActionInvocation },
    /// Acts on that window, and dropped once it has closed.
    ServerAction { window_id: WindowId, action: ServerAction },
    /// Paint every window again; no handler runs.
    Redraw,
    /// Changes a setting for every window, between handlers.
    Configure(SettingChange),
    /// Its event, sent once it is due unless its [`Timer`] has been cancelled or dropped.
    Later(Delayed),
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

    #[doc(hidden)]
    fn spawn_save(&self, save: Pin<Box<dyn Future<Output = ()> + Send>>) {
        tokio::spawn(save);
    }

    #[doc(hidden)]
    fn save_failed(&self, message: String) {
        self.dispatch(DispatchMessage::Event(AnyEvent::new::<UserNotification>(
            Notification::error(message),
        )));
    }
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

    pub(crate) fn spawn_save(&self, save: impl Future<Output = ()> + Send + 'static) {
        self.sink.spawn_save(Box::pin(save));
    }

    pub(crate) fn save_failed(&self, message: String) {
        self.sink.save_failed(message);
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
    pub fn dispatch_server_action_in(&self, window_id: WindowId, action: ServerAction) {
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

#[cfg(test)]
mod tests;
