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

    assert_eq!(AnyEvent::new_in::<TerminalEvent>(OTHER_WINDOW, input).window(), Some(OTHER_WINDOW));
}
