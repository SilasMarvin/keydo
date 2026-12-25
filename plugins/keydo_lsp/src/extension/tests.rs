use keydo_core::buffer::events::BufferOpened;
use keydo_core::transaction::Transaction;

use super::*;
use crate::servers::CapabilitiesLearned;
use crate::servers::LearnedCapabilities;
use crate::servers::Outbound;
use crate::tests::notices;
use crate::tests::sent;
use crate::tests::sync::Serving;
use crate::wire::capabilities::Capabilities;

/// A plugin with `fake` attached to an open buffer holding `text`.
fn serving(text: &str) -> Serving {
    let mut serving = Serving::new(text);
    serving.deliver::<BufferOpened>(serving.buffer_id());
    let _opened = sent(&mut serving.received);
    serving
}

fn goal_at(serving: &Serving, at: usize) -> Ask {
    Ask {
        server: "fake".into(),
        buffer_id: serving.buffer_id(),
        method: "$/lean/plainGoal".into(),
        at: Some(at),
        params: Map::new(),
        channel: "goal".into(),
    }
}

fn put(serving: &mut Serving, ask: &Ask) {
    let plugin = serving.plugged.plugin();
    serving.stage.handle(|ctx| plugin.ask_server(ask, ctx)).expect("asked");
}

/// The answers passed on so far, after handing the plugin the replies it was waiting on.
fn answered(serving: &mut Serving) -> Vec<Answered> {
    let mut answered = Vec::new();
    for event in serving.events() {
        match event.into_payload::<ServerAnswered>() {
            Ok(answer) => answered.push(answer),
            Err(event) => serving.stage.deliver_event(&mut serving.plugged, event),
        }
    }
    let passed_on = serving.events();
    answered.extend(
        passed_on.into_iter().filter_map(|event| event.into_payload::<ServerAnswered>().ok()),
    );
    answered
}

#[tokio::test]
async fn a_question_names_the_document_and_the_position_and_keeps_its_own_params() {
    let mut serving = serving("theorem t : True := by\n  trivial\n");
    let mut ask = goal_at(&serving, 25);
    ask.params.insert("extra".into(), json!(1));

    put(&mut serving, &ask);

    let [Outbound::Request { method, params, .. }] = &sent(&mut serving.received)[..] else {
        panic!("one request");
    };
    assert_eq!(method, "$/lean/plainGoal");
    assert_eq!(params["position"], json!({ "line": 1, "character": 2 }));
    assert!(params["textDocument"]["uri"].as_str().is_some_and(|uri| uri.ends_with("main.rs")));
    assert_eq!(params["extra"], 1);
}

#[tokio::test]
async fn the_next_question_on_a_channel_withdraws_the_last_and_drops_its_answer() {
    let mut serving = serving("x\n");
    let (earlier, later) = (goal_at(&serving, 0), goal_at(&serving, 1));
    put(&mut serving, &earlier);
    put(&mut serving, &later);

    let mut replies = Vec::new();
    let mut cancelled = Vec::new();
    for outbound in sent(&mut serving.received) {
        match outbound {
            Outbound::Request { id, reply, .. } => replies.push((id, reply)),
            Outbound::Cancel { id } => cancelled.push(id),
            _ => {}
        }
    }
    let [(first, first_reply), (_, second_reply)] =
        <[_; 2]>::try_from(replies).ok().expect("two asked");
    assert_eq!(cancelled, [first]);
    first_reply(Ok(json!("old")));
    second_reply(Ok(json!("new")));

    let answered = answered(&mut serving);
    let [answer] = &answered[..] else { panic!("one answer passed on: {answered:?}") };
    assert_eq!(answer.result, Ok(json!("new")));
    assert_eq!(answer.at, Some(1));
    assert_eq!(answer.channel, "goal");
}

#[tokio::test]
async fn saving_as_withdraws_questions_about_the_previous_document() {
    let mut serving = serving("x\n");
    let ask = goal_at(&serving, 0);
    put(&mut serving, &ask);
    let Some(Outbound::Request { id, reply, .. }) = sent(&mut serving.received).pop() else {
        panic!("one request");
    };

    serving.save_as("other.rs");
    assert!(sent(&mut serving.received).iter().any(|message| {
        matches!(message, Outbound::Cancel { id: cancelled } if *cancelled == id)
    }));
    reply(Ok(json!("old")));
    assert!(answered(&mut serving).is_empty());
}

#[tokio::test]
async fn a_question_in_flight_when_its_server_goes_is_answered_as_disconnected() {
    let mut serving = serving("x\n");
    let ask = goal_at(&serving, 0);
    put(&mut serving, &ask);
    let [Outbound::Request { reply, .. }] = &mut sent(&mut serving.received)[..] else {
        panic!("one request");
    };
    let reply = std::mem::replace(reply, Box::new(|_| {}));
    let buffer_id = serving.buffer_id();
    let server = serving.plugged.plugin().tracked[&buffer_id].servers[0].clone();

    serving.plugged.plugin().forget(&server);
    reply(Err(RequestFailed::Disconnected { method: "$/lean/plainGoal".into() }));

    let answered = answered(&mut serving);
    let [answer] = &answered[..] else { panic!("one answer: {answered:?}") };
    assert_eq!(answer.result, Err(AskFailed::Disconnected { server: "fake".into() }));
}

#[tokio::test]
async fn a_question_about_an_edit_the_server_has_not_heard_leaves_the_last_one_asked() {
    let mut serving = serving("x\n");
    let earlier = goal_at(&serving, 0);
    put(&mut serving, &earlier);
    let [Outbound::Request { reply, .. }] = &mut sent(&mut serving.received)[..] else {
        panic!("one request");
    };
    let reply = std::mem::replace(reply, Box::new(|_| {}));
    let buffer = serving.stage.env().buffers().get_from_handle(serving.stage.buffer());
    {
        let mut buffer = buffer.write();
        let change = Transaction::change(buffer.rope(), [(0, 0, Some("y".into()))].into_iter());
        let (epoch, configured) =
            (buffer.history().mutation_epoch(), serving.stage.env().live_config().load());
        buffer.apply(change.changes(), epoch, configured.runtime.languages()).expect("applies");
    }

    let later = goal_at(&serving, 1);
    put(&mut serving, &later);
    reply(Ok(json!("earlier")));

    assert!(sent(&mut serving.received).is_empty(), "neither withdrawn nor asked");
    let results: Vec<_> = answered(&mut serving).into_iter().map(|answer| answer.result).collect();
    assert_eq!(results, [Err(AskFailed::Behind), Ok(json!("earlier"))]);
}

#[tokio::test]
async fn a_server_finishing_its_handshake_is_heard_with_the_buffers_it_holds() {
    let mut serving = serving("x\n");
    let learned = LearnedCapabilities {
        server: serving.server.clone(),
        capabilities: Capabilities::default(),
    };

    serving.deliver::<CapabilitiesLearned>(learned);

    let started: Vec<Started> = serving
        .events()
        .into_iter()
        .filter_map(|event| event.into_payload::<ServerStarted>().ok())
        .collect();
    assert_eq!(started, [Started::new("fake", vec![serving.buffer_id()])]);
}

#[tokio::test]
async fn a_server_not_attached_to_the_buffer_is_answered_for_at_once() {
    let mut serving = serving("x\n");
    let ask = Ask { server: "lean".into(), ..goal_at(&serving, 0) };

    put(&mut serving, &ask);

    assert!(sent(&mut serving.received).is_empty(), "nobody asked");
    let answered = answered(&mut serving);
    let [answer] = &answered[..] else { panic!("one answer") };
    assert_eq!(answer.result, Err(AskFailed::NotAttached { server: "lean".into() }));
}

#[test]
fn a_notification_names_the_file_its_document_is() {
    let server = crate::tests::key("lean");
    let params = json!({ "textDocument": { "uri": "file:///w/a.lean", "version": 3 } });

    let notified = Notified::new(server.name.clone(), "$/lean/fileProgress", params);

    assert_eq!(notified.path, Some(PathBuf::from("/w/a.lean")));
    assert_eq!(notified.server, "lean");
    assert_eq!(Notified::new(server.name, "$/x", json!({})).path, None);
}

#[tokio::test]
async fn a_reopened_buffer_is_closed_and_opened_again_at_what_the_server_holds() {
    let mut serving = serving("theorem t : True := by\n  trivial\n");
    let reopen =
        |server: &str| Reopen { server: server.into(), buffer_ids: vec![serving.buffer_id()] };
    let (theirs, ours) = (reopen("lean"), reopen("fake"));
    let plugin = serving.plugged.plugin();

    serving.stage.handle(|ctx| plugin.reopen_documents(&theirs, ctx)).expect("reopened");
    assert!(sent(&mut serving.received).is_empty(), "lean is not attached");

    serving.stage.handle(|ctx| plugin.reopen_documents(&ours, ctx)).expect("reopened");
    let [Notice::DidClose { uri: closed }, Notice::DidOpen { uri: opened, text, .. }] =
        &notices(&mut serving.received)[..]
    else {
        panic!("a close and an open");
    };
    assert_eq!(closed, opened);
    assert_eq!(text.to_string(), "theorem t : True := by\n  trivial\n");
}
