use super::*;
use crate::engine::ordering::LoopId;
use crate::engine::ordering::ON_LOOP;

#[tokio::test]
async fn what_a_key_dispatches_is_handled_before_the_keys_queued_behind_it() {
    let (mut runner, window_id, log, mut dispatched) =
        noting_runner(&[("a", &[Then::Act("after a")]), ("b", &[])]);

    run_batch(&mut runner, keys(window_id, "ab")).await;

    assert_eq!(*log.lock().expect("log"), ["a", "after a", "b"]);
    assert!(!runner.dispatch_sink.has_unhandled(), "nothing is left for later");
    assert!(dispatched.try_recv().is_err(), "and nothing went round the channel");
}

#[tokio::test]
async fn an_action_and_all_it_leads_to_are_handled_before_the_action_sent_after_it() {
    let (mut runner, window_id, log, _dispatched) = noting_runner(&[
        ("a", &[Then::Act("x"), Then::Act("y")]),
        ("x", &[Then::Tell("heard")]),
        ("heard", &[Then::Act("after")]),
        ("b", &[]),
    ]);

    run_batch(&mut runner, keys(window_id, "ab")).await;

    assert_eq!(*log.lock().expect("log"), ["a", "x", "heard", "after", "y", "b"]);
}

#[tokio::test]
async fn events_are_handled_in_the_order_sent_and_before_an_action_sent_ahead_of_them() {
    let (mut runner, window_id, log, _dispatched) = noting_runner(&[
        ("a", &[Then::Act("x"), Then::Tell("first"), Then::Tell("second")]),
        ("first", &[Then::Tell("third")]),
        ("b", &[]),
    ]);

    run_batch(&mut runner, keys(window_id, "ab")).await;

    assert_eq!(*log.lock().expect("log"), ["a", "first", "second", "third", "x", "b"]);
}

/// The next timer to come due, skipping whatever else reaches the channel first.
async fn timer_due(dispatched: &mut mpsc::UnboundedReceiver<EngineMsg>) -> EngineMsg {
    loop {
        match dispatched.recv().await.expect("the runner holds the channel") {
            due @ EngineMsg::TimerDue { .. } => return due,
            _ => continue,
        }
    }
}

#[tokio::test]
async fn a_timer_is_handled_once_it_comes_due_and_not_with_what_was_sent_beside_it() {
    let (mut runner, window_id, log, mut dispatched) =
        noting_runner(&[("a", &[Then::After("late"), Then::Tell("now")]), ("b", &[])]);

    run_batch(&mut runner, keys(window_id, "ab")).await;
    assert_eq!(*log.lock().expect("log"), ["a", "now", "b"]);

    let due = timer_due(&mut dispatched).await;
    run_batch(&mut runner, VecDeque::from([due])).await;
    assert_eq!(*log.lock().expect("log"), ["a", "now", "b", "late"]);
}

#[tokio::test]
async fn a_timer_cancelled_after_it_came_due_is_not_handled() {
    static ARMED: Armed = Mutex::new(Vec::new());
    let (mut runner, window_id, log, mut dispatched) =
        noting_runner(&[("a", &[Then::Arm("late", &ARMED)])]);
    run_batch(&mut runner, keys(window_id, "a")).await;
    let due = timer_due(&mut dispatched).await;

    ARMED.lock().expect("armed").clear();
    run_batch(&mut runner, VecDeque::from([due])).await;

    assert_eq!(*log.lock().expect("log"), ["a"]);
}

#[tokio::test]
async fn an_edit_is_announced_before_an_action_its_handler_dispatched() {
    let (mut runner, window_id, log, _dispatched) =
        noting_runner(&[("a", &[Then::Edit, Then::Act("x")])]);

    run_batch(&mut runner, keys(window_id, "a")).await;

    assert_eq!(*log.lock().expect("log"), ["a", "edited", "x"]);
}

#[tokio::test]
async fn a_dispatch_from_a_task_the_loop_spawned_waits_behind_what_is_queued() {
    let (runner, window_id, _log, mut dispatched) = noting_runner(&[("a", &[])]);
    let bus = runner.bus();

    let spawned = async move {
        tokio::spawn(async move { bus.dispatch_invocation_in(window_id, note("a")) }).await
    };
    ON_LOOP.scope(runner.dispatch_sink.loop_id, spawned).await.expect("the task dispatches");

    assert!(!runner.dispatch_sink.has_unhandled());
    assert!(matches!(
        dispatched.try_recv(),
        Ok(EngineMsg::Dispatch { message: DispatchMessage::Action { .. } })
    ));
}

#[tokio::test]
async fn a_dispatch_from_another_loop_waits_behind_what_is_queued() {
    let (runner, window_id, _log, mut dispatched) = noting_runner(&[("a", &[])]);
    let bus = runner.bus();

    ON_LOOP.scope(LoopId::next(), async { bus.dispatch_invocation_in(window_id, note("a")) }).await;

    assert!(!runner.dispatch_sink.has_unhandled());
    assert!(dispatched.try_recv().is_ok());
}

#[tokio::test]
async fn many_dispatches_from_one_handler_are_all_handled_before_the_queued_input() {
    let burst = vec![Then::Act("w"); 2 * Runner::MAX_DEPTH];
    let (mut runner, window_id, log, _dispatched) =
        noting_runner(&[("a", burst.as_slice()), ("b", &[])]);

    run_batch(&mut runner, keys(window_id, "ab")).await;

    let log = log.lock().expect("log");
    assert_eq!(log.iter().position(|name| name == "b"), Some(burst.len() + 1));
}

#[tokio::test]
async fn actions_that_never_stop_give_way_to_the_queued_input() {
    let (mut runner, window_id, log, mut dispatched) = noting_runner(&[
        ("a", &[Then::Act("again")]),
        ("again", &[Then::Act("again")]),
        ("b", &[]),
    ]);

    run_batch(&mut runner, keys(window_id, "ab")).await;

    let log = log.lock().expect("log");
    let b = log.iter().position(|name| name == "b").expect("the next key still runs");
    assert_eq!(b, Runner::MAX_DEPTH, "once the chain is that deep");
    assert!(log[b + 1..].iter().all(|name| name == "again"), "then the rest resume");
    assert!(runner.dispatch_sink.has_unhandled(), "and wait for the loop to come back");
    assert!(dispatched.try_recv().is_err(), "without going round the channel");
}

#[tokio::test]
async fn events_that_never_stop_give_way_to_a_waiting_action_and_the_queued_input() {
    let (mut runner, window_id, log, _dispatched) = noting_runner(&[
        ("a", &[Then::Act("x"), Then::Tell("again")]),
        ("again", &[Then::Tell("again")]),
        ("b", &[]),
    ]);

    run_batch(&mut runner, keys(window_id, "ab")).await;

    let log = log.lock().expect("log");
    let deep = Runner::MAX_DEPTH;
    assert_eq!(log[deep..deep + 2], ["x", "b"], "once the chain is that deep");
    assert!(log[deep + 2..].iter().all(|name| name == "again"), "then the rest resume");
    assert!(runner.dispatch_sink.has_unhandled(), "and wait for the loop to come back");
}
