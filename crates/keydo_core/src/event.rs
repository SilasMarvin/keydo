use std::any::Any;
use std::any::TypeId;

use keydo_types::WindowId;

use crate::context::EventScope;
use crate::context::Global;
use crate::context::InWindow;

/// Something that happened, which plugins can listen for.
pub trait Event: Send + Sync + 'static {
    type Payload: Send + Sync + 'static;

    /// [`Global`], delivered to every window and once with no window; or [`InWindow`], delivered
    /// to the one window named when it is dispatched.
    type Scope: EventScope;
}

/// An event with its type erased, as the engine carries it.
#[derive(Debug)]
pub struct AnyEvent {
    pub(crate) event_type: TypeId,
    pub(crate) event_name: &'static str,
    pub(crate) payload: Box<dyn Any + Send + Sync>,
    /// The window an [`InWindow`] event is for; `None` for a global one.
    window: Option<WindowId>,
}

impl AnyEvent {
    /// An event for every window.
    pub fn new<E: Event<Scope = Global>>(payload: E::Payload) -> Self {
        Self::erased::<E>(None, payload)
    }

    /// An event for `window` only.
    pub fn new_in<E: Event<Scope = InWindow>>(window: WindowId, payload: E::Payload) -> Self {
        Self::erased::<E>(Some(window), payload)
    }

    /// An event for `window`, or every window; the caller has checked that agrees with `E`.
    pub(crate) fn erased<E: Event>(window: Option<WindowId>, payload: E::Payload) -> Self {
        Self {
            event_type: TypeId::of::<E>(),
            event_name: std::any::type_name::<E>(),
            payload: Box::new(payload),
            window,
        }
    }

    /// The window this goes to, or `None` for every window.
    pub fn window(&self) -> Option<WindowId> {
        self.window
    }

    /// Whether this is an `E`.
    pub fn is<E: Event>(&self) -> bool {
        self.event_type == TypeId::of::<E>()
    }

    /// Its payload, when this is an `E`.
    pub fn payload<E: Event>(&self) -> Option<&E::Payload> {
        if !self.is::<E>() {
            return None;
        }
        self.payload.downcast_ref()
    }

    /// Its payload, when this is an `E`; itself otherwise.
    pub fn into_payload<E: Event>(self) -> Result<E::Payload, Self> {
        if !self.is::<E>() {
            return Err(self);
        }
        Ok(*self.payload.downcast().expect("an event's payload is its type's"))
    }

    /// The event's type name, for logs.
    pub fn name(&self) -> &'static str {
        self.event_name
    }

    pub(crate) fn event_type(&self) -> TypeId {
        self.event_type
    }

    pub(crate) fn erased_payload(&self) -> &(dyn Any + Send + Sync) {
        &*self.payload
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::term::TerminalEvent;
    use crate::term::TerminalInputEvent;
    use crate::window::WindowClosed;

    const WINDOW: WindowId = WindowId::new(7);
    const OTHER_WINDOW: WindowId = WindowId::new(3);

    struct AboutNothing;

    impl Event for AboutNothing {
        type Payload = ();
        type Scope = Global;
    }

    #[test]
    fn a_global_event_is_for_no_one_window() {
        assert_eq!(AnyEvent::new::<AboutNothing>(()).window(), None);
    }

    #[test]
    fn a_closed_window_carries_its_id_and_is_for_no_one_window() {
        assert_eq!(AnyEvent::new::<WindowClosed>(WINDOW).window(), None);
    }

    #[test]
    fn a_payload_is_read_only_as_its_own_event() {
        let closed = AnyEvent::new::<WindowClosed>(WINDOW);

        assert!(closed.is::<WindowClosed>());
        assert_eq!(closed.payload::<WindowClosed>(), Some(&WINDOW));
        assert_eq!(closed.payload::<AboutNothing>(), None);
        let closed = closed.into_payload::<AboutNothing>().expect_err("not about nothing");
        assert_eq!(closed.into_payload::<WindowClosed>().ok(), Some(WINDOW));
    }

    #[test]
    fn input_is_for_the_window_it_happened_in() {
        let input = TerminalInputEvent { input: crossterm::event::Event::FocusGained };

        assert_eq!(
            AnyEvent::new_in::<TerminalEvent>(OTHER_WINDOW, input).window(),
            Some(OTHER_WINDOW)
        );
    }
}
