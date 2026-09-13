//! Getting a server task's results onto the main loop.
//!
//! [`DispatchBus`] is bound to the window that handed it out, and an event addressed to a
//! window that has since closed is dropped — not retried, not rerouted. A server connection
//! outlives any one window, so a bus captured when the server started stops working the
//! moment that window does, and every diagnostic after it is silently lost.
//!
//! Diagnostics are not window-scoped anyway: they belong to a buffer, and the buffer outlives
//! the window showing it. So the bus is not captured. Handlers refresh this with the bus they
//! were called with — which is necessarily live, since a dead window delivers no events — and
//! server tasks send through whatever is current.

use std::sync::Arc;
use std::sync::OnceLock;
use std::sync::RwLock;

use keydo_core::dispatch::DispatchBus;
use keydo_core::event::KeydoEvent;

#[derive(Default)]
pub struct Courier {
    bus: RwLock<Option<DispatchBus>>,
}

impl Courier {
    /// Adopt the bus a handler was called with. Cheap and idempotent while the window holds.
    pub fn refresh(&self, bus: &DispatchBus) {
        let current = self.bus.read().expect("not poisoned").clone();
        if current.is_some_and(|current| current.window_id() == bus.window_id()) {
            return;
        }
        *self.bus.write().expect("not poisoned") = Some(bus.clone());
    }

    /// Send `payload` to the main loop. Dropped when no window has been seen yet, which is
    /// only true before the first event any plugin handles.
    pub fn send<E: KeydoEvent>(&self, payload: E::Payload)
    where
        E::Payload: Send + Sync + 'static,
    {
        let bus = self.bus.read().expect("not poisoned").clone();
        match bus {
            Some(bus) => bus.dispatch_event::<E>(payload),
            None => tracing::debug!("no window to deliver {} to", std::any::type_name::<E>()),
        }
    }
}

/// The process-global courier. The plugin is a singleton and its server tasks are detached,
/// so this is how they reach the editor.
pub fn courier() -> &'static Arc<Courier> {
    static COURIER: OnceLock<Arc<Courier>> = OnceLock::new();
    COURIER.get_or_init(|| Arc::new(Courier::default()))
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use keydo_core::dispatch::DispatchMessage;
    use keydo_core::dispatch::DispatchSink;
    use keydo_core::window::WindowId;

    use super::*;

    struct Count(Mutex<usize>);

    impl DispatchSink for Count {
        fn dispatch(&self, _window_id: WindowId, _message: DispatchMessage) {
            *self.0.lock().expect("not poisoned") += 1;
        }
    }

    struct Ping;

    impl KeydoEvent for Ping {
        type Payload = ();
    }

    fn bus(window: WindowId) -> (Arc<Count>, DispatchBus) {
        let sink = Arc::new(Count(Mutex::new(0)));
        (sink.clone(), DispatchBus::new(window, sink))
    }

    #[test]
    fn nothing_is_sent_before_a_window_is_seen() {
        let courier = Courier::default();
        courier.send::<Ping>(());
    }

    #[test]
    fn a_later_window_takes_over_from_an_earlier_one() {
        let courier = Courier::default();
        let (first_sink, first) = bus(1);
        let (second_sink, second) = bus(2);

        courier.refresh(&first);
        courier.send::<Ping>(());
        assert_eq!(*first_sink.0.lock().expect("not poisoned"), 1);

        // The window the server started under closed; the next handler runs under a new one.
        courier.refresh(&second);
        courier.send::<Ping>(());
        assert_eq!(*second_sink.0.lock().expect("not poisoned"), 1);
        assert_eq!(
            *first_sink.0.lock().expect("not poisoned"),
            1,
            "the closed window receives nothing further"
        );
    }

    #[test]
    fn refreshing_with_the_same_window_keeps_delivering() {
        let courier = Courier::default();
        let (sink, bus) = bus(7);
        courier.refresh(&bus);
        courier.refresh(&bus);
        courier.send::<Ping>(());
        assert_eq!(*sink.0.lock().expect("not poisoned"), 1);
    }
}
