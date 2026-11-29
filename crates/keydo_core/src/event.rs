use std::any::Any;
use std::any::TypeId;

use crate::context::EventScope;
use crate::context::Global;
use crate::context::InWindow;
use crate::window::WindowId;

/// Something that happened, which plugins can listen for.
pub trait KeydoEvent: Send + Sync + 'static {
    type Payload: Send + Sync + 'static;

    /// [`Global`], delivered to every window and once with no window; or [`InWindow`], delivered
    /// to the one window named when it is dispatched.
    type Scope: EventScope;
}

/// Represents a single, type-erased event instance.
#[derive(Debug)]
pub struct Event {
    pub event_type: TypeId,
    pub event_name: &'static str,
    pub payload: Box<dyn Any + Send + Sync>,
    /// The window an [`InWindow`] event is for; `None` for a global one.
    window: Option<WindowId>,
}

impl Event {
    /// An event for every window.
    pub fn new<E: KeydoEvent<Scope = Global>>(payload: E::Payload) -> Self {
        Self::erased::<E>(None, payload)
    }

    /// An event for `window` only.
    pub fn new_in<E: KeydoEvent<Scope = InWindow>>(window: WindowId, payload: E::Payload) -> Self {
        Self::erased::<E>(Some(window), payload)
    }

    /// An event for `window`, or every window; the caller has checked that agrees with `E`.
    pub(crate) fn erased<E: KeydoEvent>(window: Option<WindowId>, payload: E::Payload) -> Self {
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
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::term::TerminalEvent;
    use crate::term::TerminalInputEvent;
    use crate::window::WindowClosed;

    struct AboutNothing;

    impl KeydoEvent for AboutNothing {
        type Payload = ();
        type Scope = Global;
    }

    #[test]
    fn a_global_event_is_for_no_one_window() {
        assert_eq!(Event::new::<AboutNothing>(()).window(), None);
    }

    #[test]
    fn a_closed_window_carries_its_id_and_is_for_no_one_window() {
        assert_eq!(Event::new::<WindowClosed>(7).window(), None);
    }

    #[test]
    fn input_is_for_the_window_it_happened_in() {
        let input =
            TerminalInputEvent { window_id: 3, input: crossterm::event::Event::FocusGained };

        assert_eq!(Event::new_in::<TerminalEvent>(3, input).window(), Some(3));
    }
}
