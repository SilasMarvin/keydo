use std::sync::Arc;
use std::time::Duration;

use parking_lot::Mutex;

use super::*;
use crate::context::Global;
use crate::test::runtime::Recorder;
use crate::test::runtime::Timers;

/// Named in the order it is heard.
struct Told;

impl KeydoEvent for Told {
    type Payload = &'static str;
    type Scope = Global;
}

/// What a recorder was sent, by the name each `Told` carries, oldest first.
fn told(recorder: &Recorder) -> Vec<&'static str> {
    recorder
        .take()
        .iter()
        .map(|event| *event.payload.downcast_ref::<&'static str>().expect("a name"))
        .collect()
}

fn timed() -> (DispatchBus, Arc<Timers>, Arc<Recorder>) {
    let recorder = Arc::new(Recorder::default());
    let timers = Arc::new(Timers::new(recorder.clone()));
    (DispatchBus::new(timers.clone()), timers, recorder)
}

/// Keeps each timer's event as it was sent, for a test to come to later.
#[derive(Default)]
struct Held(Mutex<Vec<Delayed>>);

impl DispatchSink for Held {
    fn dispatch(&self, message: DispatchMessage) {
        if let DispatchMessage::Later(delayed) = message {
            self.0.lock().push(delayed);
        }
    }
}

#[test]
fn a_timer_held_until_it_fires_delivers_its_event_once() {
    let (bus, timers, recorder) = timed();

    let timer = bus.dispatch_event_after::<Told>(Duration::from_secs(60), "late");
    assert!(told(&recorder).is_empty(), "nothing is sent before it is due");

    assert_eq!(timers.fire(), 1);
    assert_eq!(timers.fire(), 0, "and it fires once");
    assert_eq!(told(&recorder), ["late"]);
    drop(timer);
}

#[test]
fn a_dropped_timer_never_delivers() {
    let (bus, timers, recorder) = timed();

    drop(bus.dispatch_event_after::<Told>(Duration::ZERO, "late"));

    assert_eq!(timers.fire(), 0);
    assert!(told(&recorder).is_empty());
}

#[test]
fn a_cancelled_timer_never_delivers() {
    let (bus, timers, recorder) = timed();

    bus.dispatch_event_after::<Told>(Duration::ZERO, "late").cancel();

    assert_eq!(timers.fire(), 0);
    assert!(told(&recorder).is_empty());
}

#[test]
fn a_timer_cancelled_after_it_came_due_never_delivers() {
    let held = Arc::new(Held::default());
    let bus = DispatchBus::new(held.clone());
    let timer = bus.dispatch_event_after::<Told>(Duration::ZERO, "late");
    let due = held.0.lock().pop().expect("the timer's event is sent to be held");
    assert!(due.due() <= Instant::now(), "it has come due");

    timer.cancel();

    assert!(due.into_event().is_none(), "the event is checked as it is about to be handled");
}

#[test]
fn a_detached_timer_fires() {
    let (bus, timers, recorder) = timed();

    bus.dispatch_event_after::<Told>(Duration::ZERO, "late").detach();

    assert_eq!(timers.fire(), 1);
    assert_eq!(told(&recorder), ["late"]);
}

#[test]
fn an_event_sent_now_goes_ahead_of_a_timer_armed_before_it() {
    let (bus, timers, recorder) = timed();

    let timer = bus.dispatch_event_after::<Told>(Duration::ZERO, "late");
    bus.dispatch_event::<Told>("now");
    timers.fire();

    assert_eq!(told(&recorder), ["now", "late"]);
    drop(timer);
}

#[test]
fn timers_fire_soonest_due_first() {
    let (bus, timers, recorder) = timed();
    let later = bus.dispatch_event_after::<Told>(Duration::from_secs(120), "later");
    let soon = bus.dispatch_event_after::<Told>(Duration::from_secs(60), "soon");
    let first = bus.dispatch_event_after::<Told>(Duration::ZERO, "first");

    timers.fire();

    assert_eq!(told(&recorder), ["first", "soon", "later"]);
    drop((later, soon, first));
}

#[test]
fn a_delay_past_what_an_instant_holds_never_delivers() {
    let (bus, timers, recorder) = timed();

    let timer = bus.dispatch_event_after::<Told>(Duration::MAX, "never");

    assert_eq!(timers.fire(), 0);
    assert!(told(&recorder).is_empty());
    timer.detach();
}

#[test]
fn a_recorder_keeps_each_timer_armed_for_the_test_to_fire() {
    let recorder = Arc::new(Recorder::default());
    let bus = DispatchBus::new(recorder.clone());

    bus.dispatch_event_after::<Told>(Duration::from_secs(60), "late").detach();

    let armed = recorder.take_later();
    assert_eq!(armed.len(), 1);
    let fired = armed.into_iter().filter_map(Delayed::into_event).count();
    assert_eq!(fired, 1, "a detached timer's event is there to fire");
}
