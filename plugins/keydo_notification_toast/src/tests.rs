use std::sync::Arc;

use keydo_core::buffer::core::Buffer as TextBuffer;
use keydo_core::config::EditorConfig;
use keydo_core::test::engine;
use keydo_core::test::engine::NoopDispatchSink;
use keydo_core::test::engine::Stage;
use keydo_core::window::handle::Handle;

use super::*;

fn stage() -> Stage {
    let buffer = TextBuffer::builder().scratch("toasts").build().expect("buffer");
    Stage::new(engine::env(EditorConfig::default()), buffer, Arc::new(NoopDispatchSink))
}

/// Mounts toasts that are up for `duration`, by themselves.
fn mounted(stage: &mut Stage, duration: Duration) -> Handle<ToastWidget> {
    stage.handle(|ctx| ctx.add_floating_render_only(ToastWidget::new(duration, 3), NOTIFICATION_Z))
}

fn placed(stage: &mut Stage, toasts: Handle<ToastWidget>) -> Rect {
    let full = stage.read_only(|ctx| ctx.window_area());
    stage.act_on(toasts, |toasts, _| toasts.area_in(full))
}

fn is_up(stage: &mut Stage, toasts: Handle<ToastWidget>) -> bool {
    !placed(stage, toasts).is_empty()
}

#[test]
fn a_toast_is_up_until_it_is_told_its_time_has_passed() {
    let mut stage = stage();
    let toasts = mounted(&mut stage, Duration::ZERO);
    let saved = Notification::info("saved");

    stage
        .act_on(toasts, |toasts, ctx| toasts.on_notification(&saved, ctx))
        .expect("it takes the toast");
    assert!(is_up(&mut stage, toasts), "its time has passed, and placing it reads no clock");

    stage
        .act_on(toasts, |toasts, ctx| toasts.on_expired(&(), ctx))
        .expect("it hears its time is up");
    assert!(!is_up(&mut stage, toasts));
}

/// A stage whose window shows toasts that are up for `duration`, as the plugin mounts them.
fn toasting(duration: Duration) -> Stage {
    let mut stage = stage();
    let mut plugin = NotificationToastPlugin::new(duration, 3);
    stage.handle(|ctx| plugin.on_window_opened(&(), ctx)).expect("the toasts mount");
    stage
}

fn shows(stage: &mut Stage, text: &str) -> bool {
    stage.draw().iter().any(|row| row.contains(text))
}

#[test]
fn a_toast_is_taken_down_once_its_timer_fires() {
    let mut stage = toasting(Duration::ZERO);
    stage.tell::<UserNotification>(Notification::info("saved"));
    assert!(shows(&mut stage, "saved"));

    assert_eq!(stage.fire_timers(), 1, "one timer, for the soonest toast");

    assert!(!shows(&mut stage, "saved"));
}

#[test]
fn a_toast_told_early_that_its_time_is_up_stays_up_and_waits_again() {
    let mut stage = toasting(Duration::from_secs(60));
    stage.tell::<UserNotification>(Notification::info("saved"));

    assert_eq!(stage.fire_timers(), 1);

    assert!(shows(&mut stage, "saved"), "its time has not passed");
    assert_eq!(stage.fire_timers(), 1, "so it waits for it again");
}

#[test]
fn once_every_toast_is_down_nothing_is_waited_for() {
    let mut stage = toasting(Duration::ZERO);
    stage.tell::<UserNotification>(Notification::info("saved"));

    stage.fire_timers();

    assert_eq!(stage.fire_timers(), 0, "the last toast down leaves no timer");
}

#[test]
fn it_is_as_tall_as_the_toasts_there_is_room_for_and_draws_those() {
    let mut stage = stage();
    let toasts = mounted(&mut stage, Duration::from_secs(60));
    for message in ["one", "two", "three", "four"] {
        let toast = Notification::info(message);
        stage
            .act_on(toasts, |toasts, ctx| toasts.on_notification(&toast, ctx))
            .expect("it takes the toast");
    }

    let placed = placed(&mut stage, toasts);

    assert_eq!(placed.height, 9, "the three newest, a line and its border each");
    let drawn = stage.act_on(toasts, |toasts, _| toasts.heights(placed.width, placed.height));
    assert_eq!(drawn, [3, 3, 3], "a draw in that area works out the same three");
}
