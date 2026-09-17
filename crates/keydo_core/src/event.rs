use std::any::Any;
use std::any::TypeId;

use crate::window::WindowId;

/// Something that happened, which plugins can listen for.
pub trait KeydoEvent: Send + Sync + 'static {
    type Payload: Send + Sync + 'static;

    /// The window this is delivered to, or `None` for every window.
    fn addressed_to(payload: &Self::Payload) -> Option<WindowId> {
        let _ = payload;
        None
    }
}

/// Represents a single, type-erased event instance.
#[derive(Debug)]
pub struct Event {
    pub event_type: TypeId,
    pub event_name: &'static str,
    pub payload: Box<dyn Any + Send + Sync>,
    /// Read off the event type at construction; private so no send site can set it.
    addressed_to: Option<WindowId>,
}

impl Event {
    pub fn new<E: KeydoEvent>(payload: E::Payload) -> Self
    where
        E::Payload: Send + Sync + 'static,
    {
        Self {
            event_type: TypeId::of::<E>(),
            event_name: std::any::type_name::<E>(),
            addressed_to: E::addressed_to(&payload),
            payload: Box::new(payload),
        }
    }

    /// The window this goes to, or `None` for every window.
    pub fn addressed_to(&self) -> Option<WindowId> {
        self.addressed_to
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
    }

    #[test]
    fn an_event_about_no_window_is_addressed_to_none() {
        assert_eq!(Event::new::<AboutNothing>(()).addressed_to(), None);
    }

    #[test]
    fn a_closed_window_carries_its_id_and_is_still_addressed_to_none() {
        assert_eq!(Event::new::<WindowClosed>(7).addressed_to(), None);
    }

    #[test]
    fn input_is_addressed_to_the_window_it_happened_in() {
        let event = Event::new::<TerminalEvent>(TerminalInputEvent {
            window_id: 3,
            input: crossterm::event::Event::FocusGained,
        });

        assert_eq!(event.addressed_to(), Some(3));
    }
}
