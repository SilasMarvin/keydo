use std::any::Any;
use std::any::TypeId;

use crate::window::WindowId;

/// Something that happened, which plugins can listen for.
///
/// An event says for itself whether it is about one window. Most are not, and take the
/// default; one that is derives the window from its own payload, so the pairing cannot be got
/// wrong at a send site — see [`TerminalEvent`](crate::term::TerminalEvent), which is a
/// keystroke in a particular window and could not be broadcast without typing into all of them.
pub trait KeydoEvent: Send + Sync + 'static {
    type Payload: Send + Sync + 'static;

    /// The window this is delivered to, or `None` for every window.
    ///
    /// Delivery, not subject: [`WindowClosed`](crate::window::WindowClosed) carries a
    /// [`WindowId`] payload and still answers `None`, because there is no window left to
    /// deliver it to.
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
    /// Read off the event type at construction, so no sender can choose a different answer.
    pub addressed_to: Option<WindowId>,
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
        assert_eq!(Event::new::<AboutNothing>(()).addressed_to, None);
    }

    /// The window is the subject, not the destination: there is none left to deliver to.
    #[test]
    fn a_closed_window_carries_its_id_and_is_still_addressed_to_none() {
        assert_eq!(Event::new::<WindowClosed>(7).addressed_to, None);
    }

    /// A keystroke reaches one window's widgets, and this is what keeps it out of the rest.
    #[test]
    fn input_is_addressed_to_the_window_it_happened_in() {
        let event = Event::new::<TerminalEvent>(TerminalInputEvent {
            window_id: 3,
            event: crossterm::event::Event::FocusGained,
        });

        assert_eq!(event.addressed_to, Some(3));
    }
}
