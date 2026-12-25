use std::path::PathBuf;
use std::sync::Arc;

use gen_lsp_types::HoverParams;
use gen_lsp_types::HoverRequest;
use gen_lsp_types::Position;
use gen_lsp_types::Range;
use gen_lsp_types::TextDocumentPositionParams;
use gen_lsp_types::WorkDoneProgressParams;
use keydo_core::dispatch::DispatchMessage;
use keydo_core::dispatch::DispatchSink;
use serde_json::json;

use super::*;

/// A bus that goes nowhere.
struct Silent;

impl DispatchSink for Silent {
    fn dispatch(&self, _message: DispatchMessage) {}
}

fn bus() -> DispatchBus {
    DispatchBus::new(Arc::new(Silent))
}

fn watcher() -> FileWatcher {
    FileWatcher::new().expect("file watcher")
}

/// Every notification shown to the user.
#[derive(Default)]
struct Shown(std::sync::Mutex<Vec<String>>);

impl DispatchSink for Shown {
    fn dispatch(&self, message: DispatchMessage) {
        let DispatchMessage::Event(event) = message else { return };
        if let Some(notification) = event.payload::<UserNotification>() {
            self.0.lock().expect("not poisoned").push(notification.message.clone());
        }
    }
}

/// Every answer a request's reply was called with.
fn answers() -> (Arc<std::sync::Mutex<Vec<Answer>>>, OnAnswer) {
    let answers = Arc::new(std::sync::Mutex::new(Vec::new()));
    let into = Arc::clone(&answers);
    (answers, Box::new(move |answer| into.lock().expect("not poisoned").push(answer)))
}

fn key(name: &str) -> ServerKey {
    ServerKey { name: name.into(), root: PathBuf::from("/owed") }
}

/// A hover question, to have something to ask.
fn hover() -> HoverParams {
    let at = TextDocumentPositionParams {
        text_document: TextDocumentIdentifier { uri: Uri("file:///owed/a.rs".into()) },
        position: Position::new(0, 0),
    };
    HoverParams {
        text_document_position_params: at,
        work_done_progress_params: WorkDoneProgressParams::default(),
    }
}

#[test]
fn a_request_dropped_by_its_session_is_answered_disconnected() {
    let mut servers = Servers::default();
    let received = servers.connect(key("gone"));
    let (answers, reply) = answers();
    servers.request::<HoverRequest>(&key("gone"), 7, &hover(), reply);

    // The session ends with the request still in its queue.
    drop(received);

    let answers = answers.lock().expect("not poisoned");
    assert!(matches!(
        answers.as_slice(),
        [Err(RequestFailed::Disconnected { method })] if method == "textDocument/hover"
    ));
}

#[test]
fn a_request_answered_is_not_answered_again_when_dropped() {
    let mut servers = Servers::default();
    let mut received = servers.connect(key("here"));
    let (answers, reply) = answers();
    servers.request::<HoverRequest>(&key("here"), 7, &hover(), reply);

    let Ok(Outbound::Request { reply, .. }) = received.try_recv() else { panic!("sent") };
    reply(Ok(Value::Null));

    assert_eq!(answers.lock().expect("not poisoned").len(), 1);
}

#[test]
fn a_request_to_a_server_that_is_not_running_is_answered_disconnected() {
    let mut servers = Servers::default();
    let (answers, reply) = answers();
    servers.request::<HoverRequest>(&key("never"), 7, &hover(), reply);

    let answers = answers.lock().expect("not poisoned");
    assert!(
        matches!(answers.as_slice(), [Err(RequestFailed::Disconnected { .. })]),
        "answered once, and as disconnected"
    );
}

/// What the user was shown when a session guarded by `ForgetOnDrop` stopped with `ended`,
/// or panicked when that is `None`.
async fn shown_when(name: &str, ended: Option<Ended>) -> Vec<String> {
    let shown = Arc::new(Shown::default());
    let forget = ForgetOnDrop {
        key: ServerKey { name: name.into(), root: PathBuf::from("/ending") },
        id: SessionId(1),
        dispatch: DispatchBus::new(shown.clone()),
        ended,
    };
    let panics = forget.ended.is_none();
    let session = tokio::spawn(async move {
        let _forget = forget;
        assert!(!panics, "a reply closure blew up");
    });
    let _ = session.await;
    shown.0.lock().expect("not poisoned").clone()
}

#[tokio::test]
async fn a_session_that_panics_is_reported_once() {
    assert_eq!(
        shown_when("panicking", None).await,
        ["panicking disconnected: the connection to it panicked"]
    );
}

#[tokio::test]
async fn a_lost_server_is_reported_once_and_a_dismissed_one_not_at_all() {
    assert_eq!(shown_when("lost", Some(Ended::Lost(None))).await, ["lost disconnected"]);
    assert!(shown_when("dismissed", Some(Ended::AsAsked)).await.is_empty());
}

#[tokio::test]
async fn asking_a_server_that_is_not_running_still_answers() {
    let mut servers = Servers::default();
    let answered = Arc::new(std::sync::Mutex::new(None));
    let into = Arc::clone(&answered);

    servers.request::<HoverRequest>(
        &ServerKey { name: "never-started".into(), root: PathBuf::from("/work") },
        1,
        &hover(),
        Box::new(move |reply| {
            *into.lock().expect("not poisoned") = Some(reply);
        }),
    );

    let reply = answered.lock().expect("not poisoned").take().expect("the reply ran");
    assert!(
        matches!(reply, Err(RequestFailed::Disconnected { method }) if method == "textDocument/hover"),
        "and said why, rather than leaving the caller waiting"
    );
}

#[tokio::test]
async fn a_missing_binary_reports_rather_than_panicking() {
    let mut servers = Servers::default();
    let config = ServerConfig::new("test", "keydo-no-such-language-server");
    let key = ServerKey { name: "missing".into(), root: PathBuf::from(".") };
    let result = servers.ensure_started(&key, &config, &bus(), &watcher());
    assert!(matches!(result, Err(StartError::NotInstalled { .. })));
    assert!(servers.is_empty(), "a server that failed to spawn is not recorded as running");
}

#[tokio::test]
async fn only_a_missing_command_counts_as_not_installed() {
    let dir = tempfile::tempdir().expect("tempdir");
    std::fs::write(dir.path().join("not-executable"), "").expect("write");
    let gone = dir.path().join("gone");
    let start = |command: &str, root: &Path| {
        let key = ServerKey { name: "start".into(), root: root.to_path_buf() };
        let config = ServerConfig::new("start", command);
        Servers::default()
            .ensure_started(&key, &config, &bus(), &watcher())
            .expect_err("cannot start")
    };

    let failed = |error| matches!(error, StartError::Spawn { .. });
    assert!(failed(start("cat", &gone)), "the root is what is missing");
    assert!(failed(start("./not-executable", dir.path())), "there, but not runnable");

    let missing = |error| matches!(error, StartError::NotInstalled { .. });
    assert!(missing(start("keydo-no-such-language-server", dir.path())));
    assert!(missing(start("keydo-no-such-language-server", &gone)));
    assert!(missing(start("./no-such-file", dir.path())));
}

#[tokio::test]
async fn a_second_buffer_reuses_the_running_server() {
    // `cat` never answers initialize, which is fine: this is about the start bookkeeping.
    let mut servers = Servers::default();
    let config = ServerConfig::new("test", "cat");
    let key = ServerKey { name: "cat".into(), root: PathBuf::from(".") };

    let watcher = watcher();
    assert!(servers.ensure_started(&key, &config, &bus(), &watcher).expect("first start"));
    assert!(!servers.ensure_started(&key, &config, &bus(), &watcher).expect("second start"));
    assert_eq!(servers.len(), 1);
    assert!(servers.is_running(&key));
}

/// The point of the whole exercise: when there are edits to send, the document does not go
/// on the wire. It still rides along inside the notice so the session can hand it back
/// later, which is why this is worth asserting rather than assuming.
#[test]
fn did_change_sends_the_edits_and_not_the_document() {
    let whole = "fn main() {}\n".repeat(500);
    let notice = Notice::DidChange {
        uri: "file:///a.rs".into(),
        version: 7,
        text: whole.as_str().into(),
        changes: Some(vec![TextDocumentContentChangePartial {
            range: Range { start: Position::new(0, 3), end: Position::new(0, 3) },
            text: "x".to_string(),
            ..Default::default()
        }]),
    };

    let Message::Notification { method, params } = notice.into_message() else {
        panic!("didChange is a notification");
    };

    assert_eq!(method, "textDocument/didChange");
    assert_eq!(params["contentChanges"].as_array().expect("changes").len(), 1);
    assert_eq!(params["contentChanges"][0]["text"], "x");
    assert!(!params.to_string().contains("fn main"), "the document itself never reached the wire");
}

#[test]
fn a_request_id_never_collides_with_the_ones_a_session_reserves() {
    let mut servers = Servers::default();

    let first = servers.next_request_id();
    assert!(
        first > SHUTDOWN_ID,
        "id {first} is one of the handshake ids, so a hover answer would match one"
    );
    assert_eq!(servers.next_request_id(), first + 1, "and no two requests share an id");
}

/// A server that never said it takes edits is told the whole document in one change.
#[test]
fn did_change_carries_the_whole_document_as_one_rangeless_edit() {
    let notice = Notice::DidChange {
        uri: "file:///a.rs".into(),
        version: 7,
        text: "fn main() {}".into(),
        changes: None,
    };
    let Message::Notification { method, params } = notice.into_message() else {
        panic!("didChange is a notification");
    };
    assert_eq!(method, "textDocument/didChange");
    assert_eq!(params["textDocument"]["version"], 7);
    assert_eq!(params["contentChanges"][0]["text"], "fn main() {}");
    assert!(
        params["contentChanges"][0].get("range").is_none(),
        "no range means whole-document replacement"
    );
}

/// Every message an edit reply put on the wire.
fn sent(mut wire: mpsc::UnboundedReceiver<Message>) -> Vec<(RequestId, Value)> {
    let mut sent = Vec::new();
    while let Ok(message) = wire.try_recv() {
        let Message::Response { id, result } = message else {
            panic!("an edit reply only ever answers");
        };
        sent.push((id, result.expect("answered, not errored")));
    }
    sent
}

#[test]
fn an_edit_reply_says_the_edit_was_applied_once() {
    let (outgoing, wire) = mpsc::unbounded_channel();
    let reply = EditReply::new(RequestId::Number(79), outgoing);

    reply.answer(Ok(()));
    reply.answer(Err("too late".into()));
    drop(reply);

    assert_eq!(sent(wire), [(RequestId::Number(79), json!({ "applied": true }))]);
}

#[test]
fn an_edit_reply_says_why_the_edit_was_not_applied() {
    let (outgoing, wire) = mpsc::unbounded_channel();
    let reply = EditReply::new(RequestId::Number(80), outgoing);

    reply.answer(Err("a.rs is gone".into()));
    drop(reply);

    assert_eq!(
        sent(wire),
        [(RequestId::Number(80), json!({ "applied": false, "failureReason": "a.rs is gone" }))]
    );
}

#[test]
fn an_edit_reply_dropped_unanswered_refuses_the_edit() {
    let (outgoing, wire) = mpsc::unbounded_channel();

    drop(EditReply::new(RequestId::Number(81), outgoing));

    let sent = sent(wire);
    assert_eq!(sent.len(), 1, "one answer, so the server is not left waiting: {sent:?}");
    assert_eq!(sent[0].0, RequestId::Number(81));
    assert_eq!(sent[0].1["applied"], json!(false));
    assert!(sent[0].1["failureReason"].is_string(), "the server is told why");
}
