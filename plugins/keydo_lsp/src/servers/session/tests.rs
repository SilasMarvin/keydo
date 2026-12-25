use std::fs;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::Mutex;

use keydo_core::dispatch::DispatchBus;
use keydo_core::dispatch::DispatchMessage;
use keydo_core::dispatch::DispatchSink;
use keydo_core::event::AnyEvent;
use keydo_core::watch::WatchEvent;
use keydo_core::watch::WatchSpec;
use serde_json::json;

use super::*;
use crate::servers::Answer;
use crate::wire::jsonrpc::RequestId;

/// Collects dispatched events so a test can assert on what reached the main loop.
#[derive(Default)]
struct Collector {
    events: Mutex<Vec<AnyEvent>>,
}

impl DispatchSink for Collector {
    fn dispatch(&self, message: DispatchMessage) {
        let DispatchMessage::Event(event) = message else { return };
        self.events.lock().expect("not poisoned").push(event);
    }
}

impl Collector {
    /// Reads the first `E`.
    fn find<E: keydo_core::event::Event, R>(&self, read: impl Fn(&E::Payload) -> R) -> Option<R> {
        self.events
            .lock()
            .expect("not poisoned")
            .iter()
            .find_map(|event| event.payload::<E>().map(&read))
    }
}

/// A session wired to channels instead of a process, plus the ends a fake server needs.
struct Harness {
    outbound: mpsc::UnboundedSender<Outbound>,
    to_session: mpsc::UnboundedSender<Message>,
    from_session: mpsc::UnboundedReceiver<Message>,
    events: Arc<Collector>,
    key: ServerKey,
    watcher: FileWatcher,
}

/// A harness whose session has completed the handshake, so requests go straight out.
async fn handshaken(name: &str, root: &str) -> Harness {
    let mut harness = harness_named(name, root);
    let _initialize = next(&mut harness).await;
    harness.to_session.send(ok_response(INITIALIZE_ID)).expect("session alive");
    let _initialized = next(&mut harness).await;
    harness
}

fn harness() -> Harness {
    harness_named("fake", "/work")
}

/// Tests share the process-global status map, so each takes its own (name, root).
fn harness_named(name: &str, root: &str) -> Harness {
    harness_configured(name, root, None)
}

/// A session started with server settings.
fn harness_configured(name: &str, root: &str, options: Option<Value>) -> Harness {
    let (session, harness) = session_for(name, root, options);
    tokio::spawn(session.run());
    harness
}

/// A session and the ends a fake server holds, with nothing driving it.
fn session_for(name: &str, root: &str, options: Option<Value>) -> (Session, Harness) {
    let mut config = ServerConfig::new(name, name);
    config.settings = options.unwrap_or_default();
    let (outgoing, from_session) = mpsc::unbounded_channel();
    let (to_session, incoming) = mpsc::unbounded_channel();
    let (notices_tx, notices) = mpsc::unbounded_channel();
    // Each session gets its own bus, so a test reads only its own events.
    let events = Arc::new(Collector::default());
    let dispatch = DispatchBus::new(events.clone());

    let key = ServerKey { name: name.to_string(), root: PathBuf::from(root) };
    let connection = transport::Transport { outgoing, incoming };
    let watcher = FileWatcher::new().expect("file watcher");
    let session = Session::new(
        key.clone(),
        SessionId(1),
        connection,
        notices,
        dispatch,
        watcher.clone(),
        &config,
    );
    let harness = Harness { outbound: notices_tx, to_session, from_session, events, key, watcher };
    (session, harness)
}

/// Waits for the session to reach `predicate`, so a test never races the task.
async fn await_state(key: &ServerKey, predicate: impl Fn(&State) -> bool) -> State {
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        loop {
            if let Some(state) = server_states().state_of(key)
                && predicate(&state)
            {
                return state;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("the session should reach the expected state within 5s")
}

/// The next message the session sends, or a panic if it stalls.
async fn next(harness: &mut Harness) -> Message {
    tokio::time::timeout(std::time::Duration::from_secs(5), harness.from_session.recv())
        .await
        .expect("the session should answer within 5s")
        .expect("the session should not close its outgoing channel")
}

fn loading(title: &str, percentage: Option<u32>) -> State {
    State::Loading { activity: Some(Activity { title: title.into(), percentage }) }
}

fn ok_response(id: i64) -> Message {
    Message::Response { id: RequestId::Number(id), result: Ok(json!({ "capabilities": {} })) }
}

#[tokio::test]
async fn the_session_opens_with_initialize() {
    let mut harness = harness();
    let Message::Request { id, method, params } = next(&mut harness).await else {
        panic!("initialize is a request");
    };
    assert_eq!(method, "initialize");
    assert_eq!(id, RequestId::Number(INITIALIZE_ID));
    assert_eq!(params["rootUri"], "file:///work");
}

#[tokio::test]
async fn every_feature_the_plugin_implements_is_declared_to_the_server() {
    let mut harness = harness();
    let Message::Request { params, .. } = next(&mut harness).await else {
        panic!("initialize is a request");
    };

    let text_document = &params["capabilities"]["textDocument"];
    for feature in [
        "rename",
        "definition",
        "references",
        "formatting",
        "hover",
        "diagnostic",
        "codeAction",
        "documentSymbol",
        "signatureHelp",
        "completion",
        "inlayHint",
    ] {
        assert!(
            text_document[feature].is_object(),
            "{feature} is implemented but not declared: {text_document}"
        );
    }
    assert_eq!(params["capabilities"]["workspace"]["configuration"], true);
    assert!(
        params["capabilities"]["workspace"]["symbol"].is_object(),
        "searching the project for a symbol is a workspace capability, not a document one"
    );
    assert_eq!(
        params["capabilities"]["workspace"]["workspaceEdit"]["documentChanges"], true,
        "a rename answers with an edit across files"
    );
    let operations = &params["capabilities"]["workspace"]["workspaceEdit"]["resourceOperations"];
    for operation in ["create", "rename", "delete"] {
        assert!(
            operations
                .as_array()
                .is_some_and(|claimed| claimed.iter().any(|value| value == operation)),
            "{operation} is implemented but not declared: {operations}"
        );
    }
}

#[tokio::test]
async fn a_servers_settings_ride_along_with_the_handshake() {
    let options = json!({ "diagnostics": { "experimental": { "enable": true } } });
    let mut harness = harness_configured("rust-analyzer", "/w", Some(options.clone()));

    let Message::Request { params, .. } = next(&mut harness).await else {
        panic!("initialize is a request");
    };

    assert_eq!(params["initializationOptions"], options);
}

/// A handshaken session with `settings`, having sent what it sends after `initialized`.
async fn configured(name: &str, settings: Option<Value>) -> Harness {
    let mut harness = harness_configured(name, "/configured", settings);
    let _initialize = next(&mut harness).await;
    harness.to_session.send(ok_response(INITIALIZE_ID)).expect("session alive");
    let _initialized = next(&mut harness).await;
    harness
}

#[tokio::test]
async fn settings_are_sent_again_once_the_server_is_initialized() {
    let settings = json!({ "yaml": { "validate": true } });
    let mut harness = configured("told-settings-test", Some(settings.clone())).await;

    let Message::Notification { method, params } = next(&mut harness).await else {
        panic!("a notification");
    };
    assert_eq!(method, "workspace/didChangeConfiguration");
    assert_eq!(params, json!({ "settings": settings }));
}

#[tokio::test]
async fn a_server_asking_for_its_configuration_gets_each_section_it_names() {
    let settings = json!({ "yaml": { "validate": true } });
    let mut harness = configured("asked-settings-test", Some(settings.clone())).await;

    let items = json!({ "items": [
            { "section": "yaml.validate" },
            { "section": "http", "scopeUri": "file:///configured/a.yaml" },
            {},
        ] });
    let request = Message::request(50, "workspace/configuration", items);
    harness.to_session.send(request).expect("session alive");

    let answer = Message::ok(RequestId::Number(50), json!([true, null, settings]));
    assert_eq!(answer_to(&mut harness, 50).await, answer);
}

#[tokio::test]
async fn a_server_with_no_settings_is_told_of_none_and_still_answered() {
    let mut harness = configured("no-settings-test", None).await;

    let items = json!({ "items": [{ "section": "gopls" }, {}] });
    let request = Message::request(51, "workspace/configuration", items);
    harness.to_session.send(request).expect("session alive");

    let answer = Message::ok(RequestId::Number(51), json!([null, null]));
    assert_eq!(next(&mut harness).await, answer, "nothing is sent before it");
}

#[tokio::test]
async fn a_configuration_request_that_cannot_be_read_is_refused() {
    let mut harness = configured("unreadable-settings-test", None).await;

    let request = Message::request(52, "workspace/configuration", json!({}));
    harness.to_session.send(request).expect("session alive");

    let Message::Response { result: Err(error), .. } = answer_to(&mut harness, 52).await else {
        panic!("refused");
    };
    assert_eq!(error.code, INVALID_PARAMS);
}

#[tokio::test]
async fn a_server_with_no_settings_is_sent_no_options_at_all() {
    let mut harness = harness();

    let Message::Request { params, .. } = next(&mut harness).await else {
        panic!("initialize is a request");
    };

    assert!(params.get("initializationOptions").is_none(), "an absent key, not a null: {params}");
}

#[tokio::test]
async fn notices_before_the_handshake_arrive_once_at_their_latest_text() {
    let (mut session, mut harness) = session_for("early-test", "/early", None);

    session.send(Outbound::Notice(Notice::DidOpen {
        uri: "file:///early/a.rs".into(),
        language_id: "rust".into(),
        version: 1,
        text: "fn a() {}".into(),
    }));
    session.send(Outbound::Notice(Notice::DidChange {
        uri: "file:///early/a.rs".into(),
        version: 2,
        text: "fn ab() {}".into(),
        changes: None,
    }));
    assert!(harness.from_session.try_recv().is_err(), "nothing precedes the handshake");

    let _ = session.handle(ok_response(INITIALIZE_ID));

    let Some(Message::Notification { method, .. }) = harness.from_session.recv().await else {
        panic!("initialized is a notification");
    };
    assert_eq!(method, "initialized", "nothing may precede the initialized notification");

    let Some(Message::Notification { method, params }) = harness.from_session.recv().await else {
        panic!("didOpen is a notification");
    };
    assert_eq!(method, "textDocument/didOpen");
    assert_eq!(params["textDocument"]["version"], 2, "the text it ended up holding");
    assert_eq!(params["textDocument"]["text"], "fn ab() {}");
    assert!(harness.from_session.try_recv().is_err(), "announced once, and that is all");
}

#[tokio::test]
async fn a_document_closed_before_the_handshake_is_never_announced() {
    let (mut session, mut harness) = session_for("closed-early-test", "/closed-early", None);

    session.send(Outbound::Notice(Notice::DidOpen {
        uri: "file:///closed-early/a.rs".into(),
        language_id: "rust".into(),
        version: 1,
        text: "fn a() {}".into(),
    }));
    session.send(Outbound::Notice(Notice::DidClose { uri: "file:///closed-early/a.rs".into() }));

    let _ = session.handle(ok_response(INITIALIZE_ID));

    let Some(Message::Notification { method, .. }) = harness.from_session.recv().await else {
        panic!("initialized is a notification");
    };
    assert_eq!(method, "initialized");
    assert!(harness.from_session.try_recv().is_err(), "nothing was announced");
}

#[tokio::test]
async fn a_notification_outside_the_protocol_is_passed_on_for_other_plugins() {
    let harness = handshaken("notified", "/notified").await;
    let params = json!({ "textDocument": { "uri": "file:///notified/a.lean" }, "processing": [] });

    harness
        .to_session
        .send(Message::notification("$/lean/fileProgress", params.clone()))
        .expect("session alive");

    let notified = tokio::time::timeout(std::time::Duration::from_secs(5), async {
        loop {
            if let Some(notified) = harness.events.find::<ServerNotified, _>(Notified::clone) {
                return notified;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("a ServerNotified event within 5s");
    assert_eq!(notified.method, "$/lean/fileProgress");
    assert_eq!(notified.path, Some(PathBuf::from("/notified/a.lean")));
    assert_eq!(notified.params, params);
}

#[tokio::test]
async fn published_diagnostics_reach_the_main_loop() {
    let mut harness = harness();
    let _initialize = next(&mut harness).await;
    harness.to_session.send(ok_response(INITIALIZE_ID)).expect("session alive");
    let _initialized = next(&mut harness).await;

    harness
        .to_session
        .send(Message::notification(
            "textDocument/publishDiagnostics",
            json!({
                "uri": "file:///work/a.rs",
                "diagnostics": [{
                    "range": { "start": { "line": 0, "character": 3 },
                               "end": { "line": 0, "character": 4 } },
                    "severity": 1,
                    "message": "cannot find value `a`",
                }],
            }),
        ))
        .expect("session alive");

    // Nothing comes back over the wire, so poll the collector instead.
    let published = tokio::time::timeout(std::time::Duration::from_secs(5), async {
        loop {
            let found = harness.events.find::<DiagnosticsPublished, _>(|published| {
                (
                    published.server.clone(),
                    published.path.clone(),
                    published.diagnostics.len(),
                    published.diagnostics[0].message.clone(),
                )
            });
            if let Some(published) = found {
                return published;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("a DiagnosticsPublished event within 5s");

    assert_eq!(published.0.name, "fake");
    assert_eq!(published.1, PathBuf::from("/work/a.rs"));
    assert_eq!(published.2, 1);
    assert_eq!(published.3, gen_lsp_types::Message::String("cannot find value `a`".into()));
}

#[tokio::test]
async fn a_server_request_is_refused_rather_than_left_hanging() {
    let mut harness = harness();
    let _initialize = next(&mut harness).await;

    harness
        .to_session
        .send(Message::request(99, "window/showMessageRequest", json!({})))
        .expect("session alive");

    let Message::Response { id, result } = next(&mut harness).await else {
        panic!("a request gets a response");
    };
    assert_eq!(id, RequestId::Number(99));
    assert_eq!(result.expect_err("unhandled methods are refused").code, -32601);
}

#[tokio::test(start_paused = true)]
async fn a_failed_initialize_ends_the_session() {
    let mut harness = harness();
    let _initialize = next(&mut harness).await;

    harness
        .to_session
        .send(Message::err(
            RequestId::Number(INITIALIZE_ID),
            ResponseError { code: -32603, message: "no workspace".into(), data: None },
        ))
        .expect("session alive");

    // Well inside the handshake deadline: the failure ends the session, not the clock.
    let closed = tokio::time::timeout(Duration::from_millis(50), harness.from_session.recv())
        .await
        .expect("the session ends on the failure rather than waiting out the handshake");
    assert!(closed.is_none(), "the session drops its sender rather than sending initialized");
}

#[tokio::test]
async fn quiescence_makes_the_server_ready_and_reopens_what_is_open() {
    let mut harness = harness_named("quiescent-test", "/quiescent");
    let _initialize = next(&mut harness).await;
    harness.to_session.send(ok_response(INITIALIZE_ID)).expect("session alive");
    let _initialized = next(&mut harness).await;

    harness
        .outbound
        .send(Outbound::Notice(Notice::DidOpen {
            uri: "file:///quiescent/a.rs".into(),
            language_id: "rust".into(),
            version: 1,
            text: "fn a() {".into(),
        }))
        .expect("session alive");
    let _did_open = next(&mut harness).await;

    harness
        .to_session
        .send(Message::notification(
            "experimental/serverStatus",
            json!({ "health": "ok", "quiescent": false }),
        ))
        .expect("session alive");
    harness
        .to_session
        .send(Message::notification(
            "experimental/serverStatus",
            json!({ "health": "ok", "quiescent": true }),
        ))
        .expect("session alive");

    let Message::Notification { method, .. } = next(&mut harness).await else {
        panic!("expected a notification");
    };
    assert_eq!(method, "textDocument/didClose");
    let Message::Notification { method, params } = next(&mut harness).await else {
        panic!("expected a notification");
    };
    assert_eq!(method, "textDocument/didOpen");
    assert_eq!(params["textDocument"]["text"], "fn a() {");

    assert_eq!(await_state(&harness.key, |state| *state == State::Ready).await, State::Ready);
}

#[tokio::test]
async fn a_check_after_a_save_does_not_leave_a_ready_server_loading() {
    let mut harness = harness_named("save-test", "/save");
    let _initialize = next(&mut harness).await;
    harness.to_session.send(ok_response(INITIALIZE_ID)).expect("session alive");
    let _initialized = next(&mut harness).await;

    harness
        .to_session
        .send(Message::notification(
            "experimental/serverStatus",
            json!({ "health": "ok", "quiescent": true }),
        ))
        .expect("session alive");
    await_state(&harness.key, |state| *state == State::Ready).await;

    // The save, and the check it sets off.
    harness
        .to_session
        .send(Message::notification(
            "$/progress",
            json!({
                "token": "rustAnalyzer/Flycheck",
                "value": { "kind": "begin", "title": "cargo check" },
            }),
        ))
        .expect("session alive");
    await_state(&harness.key, |state| state.is_loading()).await;

    harness
        .to_session
        .send(Message::notification(
            "$/progress",
            json!({
                "token": "rustAnalyzer/Flycheck",
                "value": { "kind": "end" },
            }),
        ))
        .expect("session alive");

    assert_eq!(
        await_state(&harness.key, |state| *state == State::Ready).await,
        State::Ready,
        "the check finished, so the server is as ready as it was before it started"
    );
}

/// Sends a request through the harness and hands back where its answer will land.
fn ask(harness: &Harness, id: i64, method: &'static str) -> Arc<Mutex<Option<Answer>>> {
    let landed = Arc::new(Mutex::new(None));
    let sink = Arc::clone(&landed);
    harness
        .outbound
        .send(Outbound::Request {
            id,
            method: method.into(),
            params: json!({}),
            reply: Box::new(move |answer| {
                *sink.lock().expect("not poisoned") = Some(answer);
            }),
        })
        .expect("session alive");
    landed
}

async fn settled(landed: &Arc<Mutex<Option<Answer>>>) -> Answer {
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        loop {
            if let Some(answer) = landed.lock().expect("not poisoned").take() {
                return answer;
            }
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("the reply never ran")
}

#[tokio::test]
async fn an_edit_a_server_asks_for_is_passed_on_for_the_main_loop_to_answer() {
    let mut harness = handshaken("apply-edit-test", "/apply-edit").await;
    let edit = json!({ "changes": { "file:///apply-edit/a.rs": [{
            "range": { "start": { "line": 0, "character": 0 },
                       "end": { "line": 0, "character": 0 } },
            "newText": "x",
        }] } });

    harness
        .to_session
        .send(Message::Request {
            id: RequestId::Number(79),
            method: "workspace/applyEdit".into(),
            params: json!({ "edit": edit }),
        })
        .expect("session alive");
    // Refused at once, so it comes out first unless the edit was answered ahead of it.
    harness
        .to_session
        .send(Message::request(80, "window/showMessageRequest", json!({})))
        .expect("session alive");

    let Message::Response { id, .. } = next(&mut harness).await else {
        panic!("expected a response");
    };
    assert_eq!(id, RequestId::Number(80), "the session did not answer the edit itself");
    let passed_on = harness.events.find::<EditRequested, _>(|edit| {
        let reply = edit.reply.as_ref().expect("the edit carries its reply");
        reply.answer(Err("could not".into()));
        edit.origin.is_none()
    });
    assert_eq!(passed_on, Some(true), "applied as an edit nobody asked for");

    let Message::Response { id, result } = next(&mut harness).await else {
        panic!("expected a response");
    };
    assert_eq!(id, RequestId::Number(79), "the answer goes to the request that asked");
    let result = result.expect("answered");
    assert_eq!(result["applied"], json!(false));
    assert_eq!(result["failureReason"], json!("could not"));
}

#[tokio::test]
async fn an_edit_a_server_asks_for_that_cannot_be_read_is_refused_with_a_reason() {
    let mut harness = handshaken("apply-edit-bad", "/apply-edit-bad").await;

    harness
        .to_session
        .send(Message::Request {
            id: RequestId::Number(80),
            method: "workspace/applyEdit".into(),
            params: json!({ "label": "no edit here" }),
        })
        .expect("session alive");

    let Message::Response { result, .. } = next(&mut harness).await else {
        panic!("expected a response");
    };
    let result = result.expect("answered");
    assert_eq!(result["applied"], json!(false));
    assert!(result["failureReason"].is_string(), "the server is told why");
    assert!(harness.events.find::<EditRequested, _>(|_| ()).is_none());
}

#[tokio::test]
async fn a_hint_refresh_request_is_answered_and_passed_on() {
    let mut harness = handshaken("hint-refresh-test", "/hint-refresh").await;

    harness
        .to_session
        .send(Message::Request {
            id: RequestId::Number(78),
            method: "workspace/inlayHint/refresh".into(),
            params: Value::Null,
        })
        .expect("session alive");

    let Message::Response { id, result } = next(&mut harness).await else {
        panic!("expected a response");
    };
    assert_eq!(id, RequestId::Number(78));
    assert!(result.is_ok());
    assert!(harness.events.find::<HintsStale, _>(|_| ()).is_some());
}

#[tokio::test]
async fn a_refresh_request_is_answered_and_passed_on() {
    let mut harness = handshaken("refresh-test", "/refresh").await;

    harness
        .to_session
        .send(Message::Request {
            id: RequestId::Number(77),
            method: "workspace/diagnostic/refresh".into(),
            params: Value::Null,
        })
        .expect("session alive");

    let Message::Response { id, result } = next(&mut harness).await else {
        panic!("expected a response");
    };
    assert_eq!(id, RequestId::Number(77));
    assert!(result.is_ok(), "refusing this leaves the server waiting");

    let told = harness.events.find::<DiagnosticsStale, _>(|_| ()).is_some();
    assert!(told, "the editor has to hear about it to do the asking");
}

#[tokio::test]
async fn a_pull_server_is_not_handed_its_documents_back() {
    let mut harness = harness_named("pull-test", "/pull");
    let _initialize = next(&mut harness).await;
    harness
        .to_session
        .send(Message::Response {
            id: RequestId::Number(INITIALIZE_ID),
            result: Ok(json!({ "capabilities": { "diagnosticProvider": {} } })),
        })
        .expect("session alive");
    let _initialized = next(&mut harness).await;

    harness
        .outbound
        .send(Outbound::Notice(Notice::DidOpen {
            uri: "file:///pull/a.rs".into(),
            language_id: "rust".into(),
            version: 1,
            text: "fn a() {".into(),
        }))
        .expect("session alive");
    let _did_open = next(&mut harness).await;

    harness
        .to_session
        .send(Message::notification(
            "experimental/serverStatus",
            json!({ "health": "ok", "quiescent": true }),
        ))
        .expect("session alive");
    await_state(&harness.key, |state| *state == State::Ready).await;

    // Nothing further should go out: no didClose, no second didOpen.
    harness.outbound.send(Outbound::Cancel { id: 999 }).expect("session alive");
    let Message::Notification { method, .. } = next(&mut harness).await else {
        panic!("expected a notification");
    };
    assert_eq!(method, "$/cancelRequest", "the documents were not re-announced");
}

#[tokio::test]
async fn the_handshake_records_what_the_server_can_do() {
    let mut harness = harness_named("caps-test", "/caps");
    let _initialize = next(&mut harness).await;
    harness
        .to_session
        .send(Message::Response {
            id: RequestId::Number(INITIALIZE_ID),
            result: Ok(json!({
                "capabilities": {
                    "workspace": { "diagnostics": { "refreshSupport": true } },
                    "textDocument": { "diagnostic": { "dynamicRegistration": false } },
                    "hoverProvider": true,
                    "definitionProvider": false,
                }
            })),
        })
        .expect("session alive");
    let _initialized = next(&mut harness).await;

    let learned = harness
        .events
        .find::<CapabilitiesLearned, _>(|learned| {
            (learned.server.name.clone(), learned.capabilities.clone())
        })
        .expect("capabilities reached the editor");
    assert_eq!(learned.0, "caps-test");
    assert!(learned.1.hover);
    assert!(!learned.1.definition);
}

#[tokio::test]
async fn winding_down_asks_before_it_exits() {
    let mut harness = handshaken("shutdown-test", "/shutdown").await;

    harness.outbound.send(Outbound::Shutdown).expect("session alive");

    let Message::Request { id, method, .. } = next(&mut harness).await else {
        panic!("expected a request");
    };
    assert_eq!(method, "shutdown");
    harness
        .to_session
        .send(Message::Response { id, result: Ok(Value::Null) })
        .expect("session alive");

    let Message::Notification { method, .. } = next(&mut harness).await else {
        panic!("expected a notification");
    };
    assert_eq!(method, "exit");
}

#[tokio::test]
async fn a_shutdown_before_the_handshake_still_goes_out() {
    let mut harness = harness_named("early-shutdown-test", "/early-shutdown");
    let _initialize = next(&mut harness).await;

    harness.outbound.send(Outbound::Shutdown).expect("session alive");

    let Message::Request { id, method, .. } = next(&mut harness).await else {
        panic!("shutdown is a request");
    };
    assert_eq!(method, "shutdown");
    harness
        .to_session
        .send(Message::Response { id, result: Ok(Value::Null) })
        .expect("session alive");

    let Message::Notification { method, .. } = next(&mut harness).await else {
        panic!("exit is a notification");
    };
    assert_eq!(method, "exit");
}

#[tokio::test]
async fn a_request_still_waiting_for_the_handshake_is_failed_when_the_session_ends() {
    let mut harness = harness_named("unsent-test", "/unsent");
    let _initialize = next(&mut harness).await;

    let landed = ask(&harness, 21, "textDocument/hover");
    drop(harness.to_session);

    let Err(RequestFailed::Disconnected { method }) = settled(&landed).await else {
        panic!("expected a disconnect");
    };
    assert_eq!(method, "textDocument/hover");
}

#[tokio::test]
async fn one_of_two_progress_streams_ending_leaves_the_other_showing() {
    let mut harness = harness_named("streams-test", "/streams");
    let _initialize = next(&mut harness).await;
    harness.to_session.send(ok_response(INITIALIZE_ID)).expect("session alive");
    let _initialized = next(&mut harness).await;

    let progress = |token: &str, value: serde_json::Value| {
        Message::notification("$/progress", json!({ "token": token, "value": value }))
    };
    for message in [
        progress("a", json!({ "kind": "begin", "title": "Setting up workspace" })),
        progress("b", json!({ "kind": "begin", "title": "Loading packages" })),
        // Answered in order, so its response means the rest were folded in.
        Message::request(30, "window/workDoneProgress/create", json!({})),
    ] {
        harness.to_session.send(message).expect("session alive");
    }
    let _granted = next(&mut harness).await;

    assert_eq!(
        server_states().state_of(&harness.key),
        Some(loading("Loading packages", None)),
        "with both running, the newest is what the panel shows"
    );

    for message in [
        progress("a", json!({ "kind": "end" })),
        Message::request(31, "window/workDoneProgress/create", json!({})),
    ] {
        harness.to_session.send(message).expect("session alive");
    }
    let _granted = next(&mut harness).await;

    assert_eq!(
        server_states().state_of(&harness.key),
        Some(loading("Loading packages", None)),
        "the stream still running is what the panel shows"
    );

    harness.to_session.send(progress("b", json!({ "kind": "end" }))).expect("session alive");
    assert_eq!(await_state(&harness.key, |state| *state == State::Ready).await, State::Ready);
}

#[tokio::test]
async fn a_request_is_answered_by_the_response_that_matches_its_id() {
    let mut harness = handshaken("request-test", "/request").await;

    let first = ask(&harness, 7, "textDocument/hover");
    let second = ask(&harness, 8, "textDocument/definition");
    let _ = next(&mut harness).await;
    let _ = next(&mut harness).await;

    // Answered out of order, which the protocol allows and the id is there to survive.
    harness
        .to_session
        .send(Message::Response {
            id: RequestId::Number(8),
            result: Ok(json!({ "which": "second" })),
        })
        .expect("session alive");

    assert_eq!(settled(&second).await.expect("answered")["which"], "second");
    assert!(
        first.lock().expect("not poisoned").is_none(),
        "the unanswered request is still waiting"
    );
}

#[tokio::test]
async fn an_error_response_reaches_the_caller_as_a_failure() {
    let mut harness = handshaken("error-test", "/error").await;

    let landed = ask(&harness, 9, "textDocument/hover");
    let _ = next(&mut harness).await;
    harness
        .to_session
        .send(Message::Response {
            id: RequestId::Number(9),
            result: Err(ResponseError {
                code: -32601,
                message: "no hover here".into(),
                data: None,
            }),
        })
        .expect("session alive");

    let Err(failure) = settled(&landed).await else {
        panic!("expected the server's error");
    };
    let RequestFailed::Server { method, code, message } = &failure else {
        panic!("expected a server error, got {failure:?}");
    };
    assert_eq!(*method, "textDocument/hover");
    assert_eq!(*code, -32601);
    assert_eq!(message, "no hover here");
    assert!(!failure.worth_asking_again(), "a method the server lacks will not appear later");
}

#[tokio::test]
async fn a_server_that_says_not_now_is_worth_asking_again() {
    let mut harness = handshaken("not-now-test", "/not-now").await;

    let landed = ask(&harness, 11, "textDocument/diagnostic");
    let _ = next(&mut harness).await;
    harness
        .to_session
        .send(Message::Response {
            id: RequestId::Number(11),
            result: Err(ResponseError {
                code: -32801,
                message: "content modified".into(),
                data: None,
            }),
        })
        .expect("session alive");

    let failure = settled(&landed).await.expect_err("the server refused for now");

    assert!(failure.worth_asking_again(), "content modified means ask again: {failure:?}");
}

#[tokio::test]
async fn a_request_outstanding_when_the_session_ends_is_failed_not_forgotten() {
    let mut harness = handshaken("dropped-test", "/dropped").await;

    let landed = ask(&harness, 11, "textDocument/definition");
    let _ = next(&mut harness).await;
    drop(harness.to_session);

    let Err(RequestFailed::Disconnected { method }) = settled(&landed).await else {
        panic!("expected a disconnect");
    };
    assert_eq!(method, "textDocument/definition");
}

#[tokio::test]
async fn cancelling_tells_the_server_and_stops_waiting_for_an_answer() {
    let mut harness = handshaken("cancel-test", "/cancel").await;

    let landed = ask(&harness, 13, "textDocument/hover");
    let _ = next(&mut harness).await;
    harness.outbound.send(Outbound::Cancel { id: 13 }).expect("session alive");

    let Message::Notification { method, params } = next(&mut harness).await else {
        panic!("expected a notification");
    };
    assert_eq!(method, "$/cancelRequest");
    assert_eq!(params["id"], 13);
    assert!(settled(&landed).await.is_err(), "the caller is told rather than left waiting");

    // A late answer to a cancelled request is not matched to anything.
    harness
        .to_session
        .send(Message::Response { id: RequestId::Number(13), result: Ok(json!({})) })
        .expect("session alive");
}

#[tokio::test]
async fn a_server_without_the_status_extension_is_ready_when_progress_ends() {
    let mut harness = harness_named("no-status-test", "/no-status");
    let _initialize = next(&mut harness).await;
    harness.to_session.send(ok_response(INITIALIZE_ID)).expect("session alive");
    let _initialized = next(&mut harness).await;

    let progress = |value: serde_json::Value| {
        Message::notification("$/progress", json!({ "token": "t", "value": value }))
    };
    harness
        .to_session
        .send(progress(json!({ "kind": "begin", "title": "Indexing" })))
        .expect("session alive");
    harness.to_session.send(progress(json!({ "kind": "end" }))).expect("session alive");

    assert_eq!(await_state(&harness.key, |state| *state == State::Ready).await, State::Ready);
}

#[tokio::test]
async fn a_status_reporting_server_is_ready_only_once_it_says_it_is_quiescent() {
    let mut harness = harness_named("mid-index-test", "/mid-index");
    let _initialize = next(&mut harness).await;
    harness.to_session.send(ok_response(INITIALIZE_ID)).expect("session alive");
    let _initialized = next(&mut harness).await;

    let progress = |value: serde_json::Value| {
        Message::notification("$/progress", json!({ "token": "t", "value": value }))
    };
    for message in [
        Message::notification(
            "experimental/serverStatus",
            json!({ "health": "ok", "quiescent": false }),
        ),
        progress(json!({ "kind": "begin", "title": "Indexing" })),
        progress(json!({ "kind": "end" })),
        // Answered in order, so its response means the rest were folded in.
        Message::request(41, "window/workDoneProgress/create", json!({})),
    ] {
        harness.to_session.send(message).expect("session alive");
    }
    let _granted = next(&mut harness).await;

    assert_eq!(
        server_states().state_of(&harness.key),
        Some(State::Loading { activity: None }),
        "the progress it showed is over, but it has not said its queue is empty"
    );
}

#[tokio::test]
async fn a_failed_handshake_is_reported_with_its_reason() {
    let mut harness = harness_named("failed-test", "/failed");
    let _initialize = next(&mut harness).await;
    harness
        .to_session
        .send(Message::err(
            RequestId::Number(INITIALIZE_ID),
            ResponseError { code: -32603, message: "no workspace".into(), data: None },
        ))
        .expect("session alive");

    let state = await_state(&harness.key, |state| matches!(state, State::Failed(_))).await;
    assert_eq!(state, State::Failed("no workspace".into()));
}

#[tokio::test]
async fn progress_moves_the_server_through_busy_and_back_to_ready() {
    let mut harness = harness_named("progress-test", "/progress");
    let _initialize = next(&mut harness).await;
    harness.to_session.send(ok_response(INITIALIZE_ID)).expect("session alive");
    let _initialized = next(&mut harness).await;
    let state = await_state(&harness.key, |state| *state != State::Starting).await;
    assert_eq!(state, State::Ready, "the handshake leaves it ready");

    let progress = |value: serde_json::Value| {
        Message::notification("$/progress", json!({ "token": "t", "value": value }))
    };

    harness
        .to_session
        .send(progress(json!({ "kind": "begin", "title": "Indexing", "percentage": 0 })))
        .expect("session alive");
    let state =
        await_state(&harness.key, |state| matches!(state, State::Loading { activity: Some(_) }))
            .await;
    assert_eq!(state, loading("Indexing", Some(0)));

    // A report names no title; the one `begin` set has to survive it.
    harness
        .to_session
        .send(progress(json!({ "kind": "report", "percentage": 60 })))
        .expect("session alive");
    let state = await_state(&harness.key, |state| {
            matches!(state, State::Loading { activity: Some(activity) } if activity.percentage == Some(60))
        })
        .await;
    assert_eq!(state, loading("Indexing", Some(60)));

    harness.to_session.send(progress(json!({ "kind": "end" }))).expect("session alive");
    assert_eq!(await_state(&harness.key, |state| *state == State::Ready).await, State::Ready);
}

#[tokio::test]
async fn a_progress_create_request_is_granted_not_refused() {
    let mut harness = harness_named("create-test", "/create");
    let _initialize = next(&mut harness).await;

    harness
        .to_session
        .send(Message::request(7, "window/workDoneProgress/create", json!({ "token": "t" })))
        .expect("session alive");

    let Message::Response { id, result } = next(&mut harness).await else {
        panic!("a request gets a response");
    };
    assert_eq!(id, RequestId::Number(7));
    assert_eq!(result.expect("granted"), Value::Null);
}

#[tokio::test(start_paused = true)]
async fn an_answer_that_renames_the_id_is_not_the_answer_to_initialize() {
    let mut harness = harness_named("stringid-test", "/stringid");
    let _initialize = next(&mut harness).await;

    // The spec says an answer carries the id it was asked with. A server that sends a string
    // where we sent a number is answering a question nobody asked.
    harness
        .to_session
        .send(Message::Response {
            id: RequestId::String(INITIALIZE_ID.to_string()),
            result: Ok(json!({ "capabilities": { "hoverProvider": true } })),
        })
        .expect("session alive");

    // No `initialized` follows, and the handshake deadline ends the session rather than
    // leaving every request queued behind a server that never answered.
    tokio::time::advance(Duration::from_secs(31)).await;
    assert!(harness.from_session.recv().await.is_none(), "the session gives up and closes");
}

#[tokio::test(start_paused = true)]
async fn a_server_given_longer_to_start_is_waited_for() {
    let (mut session, harness) = session_for("slow-test", "/slow", None);
    session.startup_timeout = Duration::from_secs(60);
    let started = tokio::time::Instant::now();

    let running = tokio::spawn(session.run());

    assert_eq!(
        told(&harness.events, "slow-test", running).await,
        ["slow-test disconnected: no answer to initialize in 60s"]
    );
    assert_eq!(started.elapsed().as_secs(), 60);
}

#[tokio::test]
async fn a_server_that_refuses_changes_is_still_told_what_it_holds() {
    let mut harness = harness_named("openclose-test", "/openclose");
    let _initialize = next(&mut harness).await;
    harness
        .to_session
        .send(Message::Response {
            id: RequestId::Number(INITIALIZE_ID),
            result: Ok(json!({
                "capabilities": { "textDocumentSync": { "openClose": true, "change": 0 } }
            })),
        })
        .expect("session alive");
    let _initialized = next(&mut harness).await;

    harness
        .outbound
        .send(Outbound::Notice(Notice::DidOpen {
            uri: "file:///openclose/a.rs".into(),
            language_id: "rust".into(),
            version: 1,
            text: "fn a() {}".into(),
        }))
        .expect("session alive");
    let Message::Notification { method, .. } = next(&mut harness).await else {
        panic!("didOpen is a notification");
    };
    assert_eq!(method, "textDocument/didOpen", "open/close is its own capability");

    // The change it did refuse stays off the wire; the save after it still goes.
    harness
        .outbound
        .send(Outbound::Notice(Notice::DidChange {
            uri: "file:///openclose/a.rs".into(),
            version: 2,
            text: "fn ab() {}".into(),
            changes: None,
        }))
        .expect("session alive");
    harness
        .outbound
        .send(Outbound::Notice(Notice::DidSave { uri: "file:///openclose/a.rs".into() }))
        .expect("session alive");

    let Message::Notification { method, .. } = next(&mut harness).await else {
        panic!("didSave is a notification");
    };
    assert_eq!(method, "textDocument/didSave", "the change was dropped, the save was not");
}

#[tokio::test]
async fn a_server_that_refuses_documents_outright_is_told_nothing() {
    let mut harness = harness_named("nosync-test", "/nosync");
    let _initialize = next(&mut harness).await;
    harness
        .to_session
        .send(Message::Response {
            id: RequestId::Number(INITIALIZE_ID),
            result: Ok(json!({ "capabilities": { "textDocumentSync": 0 } })),
        })
        .expect("session alive");
    let _initialized = next(&mut harness).await;

    harness
        .outbound
        .send(Outbound::Notice(Notice::DidOpen {
            uri: "file:///nosync/a.rs".into(),
            language_id: "rust".into(),
            version: 1,
            text: "fn a() {}".into(),
        }))
        .expect("session alive");

    let seen =
        tokio::time::timeout(std::time::Duration::from_millis(250), harness.from_session.recv())
            .await;
    assert!(seen.is_err(), "a sync kind of 0 refuses everything: {seen:?}");
}

#[tokio::test]
async fn a_repeated_initialize_answer_does_not_reopen_every_document() {
    let mut harness = harness_named("dupinit-test", "/dupinit");
    let _initialize = next(&mut harness).await;
    harness.to_session.send(ok_response(INITIALIZE_ID)).expect("session alive");
    let _initialized = next(&mut harness).await;

    harness
        .outbound
        .send(Outbound::Notice(Notice::DidOpen {
            uri: "file:///dupinit/a.rs".into(),
            language_id: "rust".into(),
            version: 1,
            text: "fn a() {}".into(),
        }))
        .expect("session alive");
    let _did_open = next(&mut harness).await;

    harness.to_session.send(ok_response(INITIALIZE_ID)).expect("session alive");

    let seen =
        tokio::time::timeout(std::time::Duration::from_millis(250), harness.from_session.recv())
            .await;
    assert!(
        seen.is_err(),
        "the handshake ran a second time and re-announced the document: {seen:?}"
    );
}

/// A session whose ending can be awaited.
fn watched(name: &str, root: &str) -> (Harness, tokio::task::JoinHandle<Ended>) {
    let (session, harness) = session_for(name, root, None);
    (harness, tokio::spawn(session.run()))
}

/// Everything the user was told over a session's life, its ending included.
async fn told(
    events: &Collector,
    server: &str,
    running: tokio::task::JoinHandle<Ended>,
) -> Vec<String> {
    // Past any startup timeout set here, so a test on paused time can reach it.
    let ended = tokio::time::timeout(Duration::from_secs(120), running)
        .await
        .expect("the session should end")
        .expect("the session should not panic");
    let mut told: Vec<String> = events
        .events
        .lock()
        .expect("not poisoned")
        .iter()
        .filter_map(|event| event.payload::<UserNotification>())
        .map(|notification| notification.message.clone())
        .collect();
    told.extend(ended.notification(server).map(|notification| notification.message));
    told
}

#[tokio::test]
async fn a_server_that_goes_away_is_reported_once_however_much_was_waiting() {
    let (mut harness, running) = watched("gone-test", "/gone");
    let _initialize = next(&mut harness).await;
    harness.to_session.send(ok_response(INITIALIZE_ID)).expect("session alive");
    let _initialized = next(&mut harness).await;
    let asked = [ask(&harness, 31, "textDocument/hover"), ask(&harness, 32, "textDocument/hover")];
    let _sent = (next(&mut harness).await, next(&mut harness).await);

    drop(harness.to_session);

    assert_eq!(told(&harness.events, &harness.key.name, running).await, ["gone-test disconnected"]);
    for landed in &asked {
        assert!(matches!(settled(landed).await, Err(RequestFailed::Disconnected { .. })));
    }
}

#[tokio::test]
async fn a_failed_initialize_is_reported_once_with_its_reason() {
    let (mut harness, running) = watched("refused-test", "/refused");
    let _initialize = next(&mut harness).await;
    harness
        .to_session
        .send(Message::err(
            RequestId::Number(INITIALIZE_ID),
            ResponseError { code: -32603, message: "no workspace".into(), data: None },
        ))
        .expect("session alive");

    assert_eq!(
        told(&harness.events, &harness.key.name, running).await,
        ["refused-test disconnected: Could not initialize: no workspace"]
    );
}

#[tokio::test(start_paused = true)]
async fn a_server_that_never_finishes_the_handshake_is_reported_once() {
    let (mut harness, running) = watched("mute-test", "/mute");
    let _initialize = next(&mut harness).await;

    assert_eq!(
        told(&harness.events, &harness.key.name, running).await,
        ["mute-test disconnected: no answer to initialize in 30s"]
    );
}

#[tokio::test]
async fn a_server_that_reported_an_error_is_still_reported_when_it_goes() {
    let (mut harness, running) = watched("unhealthy-test", "/unhealthy");
    let _initialize = next(&mut harness).await;
    harness.to_session.send(ok_response(INITIALIZE_ID)).expect("session alive");
    let _initialized = next(&mut harness).await;
    for message in [
        Message::notification(
            "experimental/serverStatus",
            json!({ "health": "error", "quiescent": true, "message": "no Cargo.toml" }),
        ),
        // Answered in order, so its response means the status was folded in.
        Message::request(42, "window/workDoneProgress/create", json!({})),
    ] {
        harness.to_session.send(message).expect("session alive");
    }
    let _granted = next(&mut harness).await;

    drop(harness.to_session);

    assert_eq!(
        told(&harness.events, &harness.key.name, running).await,
        ["unhealthy-test reports: no Cargo.toml", "unhealthy-test disconnected"]
    );
}

#[tokio::test]
async fn a_session_nobody_can_ask_anything_winds_down_quietly() {
    let (mut harness, running) = watched("released-test", "/released");
    let _initialize = next(&mut harness).await;
    harness.to_session.send(ok_response(INITIALIZE_ID)).expect("session alive");
    let _initialized = next(&mut harness).await;
    let landed = ask(&harness, 51, "textDocument/hover");
    let _hover = next(&mut harness).await;

    drop(harness.outbound);

    let wound_down = tokio::time::timeout(Duration::from_secs(5), harness.from_session.recv());
    let Some(Message::Request { id, method, .. }) = wound_down.await.expect("in time") else {
        panic!("shutdown is a request");
    };
    assert_eq!(method, "shutdown");
    harness
        .to_session
        .send(Message::Response { id, result: Ok(Value::Null) })
        .expect("session alive");
    assert!(told(&harness.events, &harness.key.name, running).await.is_empty());
    assert!(matches!(settled(&landed).await, Err(RequestFailed::Cancelled)));
}

/// The answer to request `id`, past any notification sent before it.
async fn answer_to(harness: &mut Harness, id: i64) -> Message {
    loop {
        let message = next(harness).await;
        if let Message::Response { id: answered, .. } = &message
            && *answered == RequestId::Number(id)
        {
            return message;
        }
    }
}

/// Registers watching `pattern` under `base` as `registration`, once it is in place.
async fn register_watching(harness: &mut Harness, id: i64, registration: &str, base: &Path) {
    let params = json!({ "registrations": [{
            "id": registration,
            "method": "workspace/didChangeWatchedFiles",
            "registerOptions": { "watchers": [
                { "globPattern": { "baseUri": uri::from_path(base), "pattern": "**/*.rs" } },
            ] },
        }] });
    let request = Message::request(id, "client/registerCapability", params);
    harness.to_session.send(request).expect("session alive");
    assert_eq!(answer_to(harness, id).await, Message::ok(RequestId::Number(id), Value::Null));
    // In place once a later watch is: the watcher takes what it is asked in order.
    let (ready, in_place) = std::sync::mpsc::channel();
    let _later = harness.watcher.watch(WatchSpec::directory(base), move |event| {
        if event == WatchEvent::Ready {
            let _ = ready.send(());
        }
    });
    in_place.recv_timeout(Duration::from_secs(10)).expect("the watch is in place");
}

/// The URIs in the next change notification the session sends.
async fn next_watched(harness: &mut Harness) -> Vec<String> {
    loop {
        if let Message::Notification { method, params } = next(harness).await
            && method == watched::METHOD
        {
            let changes = params["changes"].as_array().expect("changes").clone();
            return changes
                .iter()
                .map(|change| change["uri"].as_str().expect("a uri").to_string())
                .collect();
        }
    }
}

/// Every URI the session tells the server changed, until it tells it `uri` did.
async fn told_until(harness: &mut Harness, uri: &str) -> Vec<String> {
    let mut told = Vec::new();
    while !told.iter().any(|told| told == uri) {
        told.extend(next_watched(harness).await);
    }
    told
}

#[tokio::test]
async fn files_a_server_registered_for_are_watched_for_it_until_it_unregisters() {
    let mut harness = handshaken("watched-test", "/watched").await;
    let (dropped, kept) =
        (tempfile::tempdir().expect("tempdir"), tempfile::tempdir().expect("tempdir"));
    register_watching(&mut harness, 40, "dropped", dropped.path()).await;

    fs::create_dir(dropped.path().join("src")).expect("mkdir");
    fs::write(dropped.path().join("src/a.rs"), "fn a() {}").expect("write");
    fs::write(dropped.path().join("b.txt"), "b").expect("write");
    let a = uri::from_path(&dropped.path().join("src/a.rs"));
    let told = told_until(&mut harness, &a).await;
    assert!(told.iter().all(|uri| *uri == a), "{told:?}");

    let params = json!({ "unregisterations": [{ "id": "dropped", "method": watched::METHOD }] });
    let request = Message::request(41, "client/unregisterCapability", params);
    harness.to_session.send(request).expect("session alive");
    assert_eq!(answer_to(&mut harness, 41).await, Message::ok(RequestId::Number(41), Value::Null));
    register_watching(&mut harness, 42, "kept", kept.path()).await;
    fs::write(dropped.path().join("c.rs"), "fn c() {}").expect("write");
    fs::write(kept.path().join("d.rs"), "fn d() {}").expect("write");

    let told = told_until(&mut harness, &uri::from_path(&kept.path().join("d.rs"))).await;
    assert!(!told.contains(&uri::from_path(&dropped.path().join("c.rs"))), "{told:?}");
}

#[tokio::test]
async fn an_unregistration_that_cannot_be_read_is_refused() {
    let mut harness = handshaken("unreadable-unregister-test", "/unreadable-unregister").await;
    // The spec spells it `unregisterations`.
    let params = json!({ "unregistrations": [{ "id": "w1", "method": watched::METHOD }] });

    let request = Message::request(43, "client/unregisterCapability", params);
    harness.to_session.send(request).expect("session alive");

    let Message::Response { result: Err(error), .. } = answer_to(&mut harness, 43).await else {
        panic!("an unreadable unregistration is refused");
    };
    assert_eq!(error.code, INVALID_PARAMS);
}

#[tokio::test]
async fn a_request_with_a_registration_that_cannot_be_read_is_refused_whole() {
    let mut harness = handshaken("unwatchable-test", "/unwatchable").await;
    let (refused, kept) =
        (tempfile::tempdir().expect("tempdir"), tempfile::tempdir().expect("tempdir"));
    let params = json!({ "registrations": [
            {
                "id": "readable",
                "method": "workspace/didChangeWatchedFiles",
                "registerOptions": { "watchers": [{ "globPattern": {
                    "baseUri": uri::from_path(refused.path()),
                    "pattern": "*.rs",
                } }] },
            },
            {
                "id": "unreadable",
                "method": "workspace/didChangeWatchedFiles",
                "registerOptions": { "watchers": [{ "globPattern": "[" }] },
            },
        ] });
    let request = Message::request(43, "client/registerCapability", params);
    harness.to_session.send(request).expect("session alive");

    let Message::Response { result, .. } = answer_to(&mut harness, 43).await else {
        panic!("answered")
    };
    assert_eq!(result.map_err(|error| error.code), Err(-32602));
    register_watching(&mut harness, 44, "kept", kept.path()).await;
    fs::write(refused.path().join("a.rs"), "fn a() {}").expect("write");
    fs::write(kept.path().join("b.rs"), "fn b() {}").expect("write");

    let told = told_until(&mut harness, &uri::from_path(&kept.path().join("b.rs"))).await;
    assert!(!told.contains(&uri::from_path(&refused.path().join("a.rs"))), "{told:?}");
}

#[tokio::test]
async fn the_server_is_told_files_can_be_watched_for_it() {
    let mut harness = harness();
    let Message::Request { params, .. } = next(&mut harness).await else {
        panic!("initialize is a request");
    };

    let watched = &params["capabilities"]["workspace"]["didChangeWatchedFiles"];
    assert_eq!(watched["dynamicRegistration"], true);
    assert_eq!(watched["relativePatternSupport"], true);
}
