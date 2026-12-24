//! The servers: how one is defined, started, spoken to, and what it is doing.

pub mod session;
pub mod status;
mod watched;

use std::borrow::Cow;
use std::collections::HashMap;
use std::path::Path;
use std::process::Stdio;
use std::sync::Mutex;
use std::sync::PoisonError;

use gen_lsp_types::ApplyWorkspaceEditRequest;
use gen_lsp_types::ApplyWorkspaceEditResult;
use gen_lsp_types::DidChangeTextDocumentNotification;
use gen_lsp_types::DidChangeTextDocumentParams;
use gen_lsp_types::DidCloseTextDocumentNotification;
use gen_lsp_types::DidCloseTextDocumentParams;
use gen_lsp_types::DidOpenTextDocumentNotification;
use gen_lsp_types::DidOpenTextDocumentParams;
use gen_lsp_types::DidSaveTextDocumentNotification;
use gen_lsp_types::DidSaveTextDocumentParams;
use gen_lsp_types::LanguageKind;
use gen_lsp_types::Request;
use gen_lsp_types::TextDocumentContentChangePartial;
use gen_lsp_types::TextDocumentContentChangeWholeDocument;
use gen_lsp_types::TextDocumentIdentifier;
use gen_lsp_types::TextDocumentItem;
use gen_lsp_types::Uri;
use gen_lsp_types::VersionedTextDocumentIdentifier;
use keydo_core::context::Global;
use keydo_core::dispatch::DispatchBus;
use keydo_core::event::Event;
use keydo_core::notification::UserNotification;
use keydo_core::watch::FileWatcher;
use ropey::Rope;
use serde_json::Value;
use snafu::Snafu;
use tokio::process::Command;
use tokio::sync::mpsc;

use crate::config::ServerConfig;
use crate::servers::session::Ended;
use crate::servers::session::SHUTDOWN_ID;
use crate::servers::session::Session;
use crate::servers::session::WIND_DOWN;
use crate::servers::status::ServerKey;
use crate::servers::status::ServerStatusChanged;
use crate::servers::status::SessionId;
use crate::servers::status::State;
use crate::servers::status::server_states;
use crate::wire::capabilities::Capabilities;
use crate::wire::jsonrpc;
use crate::wire::jsonrpc::Message;
use crate::wire::jsonrpc::RequestId;
use crate::wire::transport;

/// Why a server did not start. Whoever reports this names the server.
#[derive(Debug, Snafu)]
pub enum StartError {
    #[snafu(display("There is no tokio runtime to drive the server connection"))]
    NoRuntime,

    #[snafu(display("The command `{command}` is not installed"))]
    NotInstalled { command: String },

    #[snafu(display("The command `{command}` could not be run"))]
    Spawn { command: String, source: std::io::Error },

    #[snafu(display("The process started without the pipes asked for"))]
    MissingPipes,
}

/// What the editor tells a server about a document; a change carries the text, and the
/// edits too for a server that asked for them.
#[derive(Debug, Clone, PartialEq, Eq)]
#[allow(
    clippy::enum_variant_names,
    reason = "the shared prefix is the protocol's: these are `textDocument/did*` notifications"
)]
pub enum Notice {
    DidOpen {
        uri: String,
        language_id: String,
        version: i32,
        text: Rope,
    },
    /// What a document now holds, and — when the server asked to be told in edits rather than
    /// in full — the edits that got it there.
    DidChange {
        uri: String,
        version: i32,
        text: Rope,
        changes: Option<Vec<TextDocumentContentChangePartial>>,
    },
    DidSave {
        uri: String,
    },
    DidClose {
        uri: String,
    },
}

impl Notice {
    pub(crate) fn into_message(self) -> Message {
        match self {
            Self::DidOpen { uri, language_id, version, text } => {
                Message::tell::<DidOpenTextDocumentNotification>(DidOpenTextDocumentParams {
                    text_document: TextDocumentItem {
                        uri: Uri(uri),
                        language_id: LanguageKind::from(language_id),
                        version,
                        text: text.to_string(),
                    },
                })
            }
            // The whole document only when there are no edits to send in its place.
            Self::DidChange { uri, version, text, changes } => {
                let content_changes = match changes {
                    Some(changes) => changes.into_iter().map(Into::into).collect(),
                    None => vec![
                        TextDocumentContentChangeWholeDocument { text: text.to_string() }.into(),
                    ],
                };
                Message::tell::<DidChangeTextDocumentNotification>(DidChangeTextDocumentParams {
                    text_document: VersionedTextDocumentIdentifier {
                        version,
                        text_document_identifier: TextDocumentIdentifier { uri: Uri(uri) },
                    },
                    content_changes,
                })
            }
            Self::DidSave { uri } => {
                Message::tell::<DidSaveTextDocumentNotification>(DidSaveTextDocumentParams {
                    text_document: TextDocumentIdentifier { uri: Uri(uri) },
                    text: None,
                })
            }
            Self::DidClose { uri } => {
                Message::tell::<DidCloseTextDocumentNotification>(DidCloseTextDocumentParams {
                    text_document: TextDocumentIdentifier { uri: Uri(uri) },
                })
            }
        }
    }
}

pub type Answer = Result<Value, RequestFailed>;

/// A request's method: the protocol's own are static, a plugin's custom ones are not.
pub type Method = Cow<'static, str>;

/// A server finished its handshake and said what it can do.
pub struct CapabilitiesLearned;

impl Event for CapabilitiesLearned {
    type Payload = LearnedCapabilities;
    type Scope = Global;
}

#[derive(Debug)]
pub struct LearnedCapabilities {
    pub server: ServerKey,
    pub capabilities: Capabilities,
}

#[derive(Debug, Snafu)]
pub enum RequestFailed {
    #[snafu(display("Could not complete {method}: {message}"))]
    Server {
        method: Method,
        /// The JSON-RPC error code.
        code: i64,
        message: String,
    },
    #[snafu(display("Could not complete {method}: The server connection ended"))]
    Disconnected { method: Method },
    /// Superseded by a newer question.
    #[snafu(display("A newer request superseded this one"))]
    Cancelled,
}

/// `ContentModified`: the document changed under the request.
const CONTENT_MODIFIED: i64 = -32801;
/// `ServerCancelled`: the server gave up, and expects to be asked again.
const SERVER_CANCELLED: i64 = -32802;

impl RequestFailed {
    /// Whether the protocol says to re-send this request.
    pub fn worth_asking_again(&self) -> bool {
        matches!(self, Self::Server { code: CONTENT_MODIFIED | SERVER_CANCELLED, .. })
    }
}

/// Runs when a request is answered, on the task that owns the connection.
pub type OnAnswer = Box<dyn FnOnce(Answer) + Send>;

pub enum Outbound {
    Notice(Notice),
    /// Ask the server to wind down.
    Shutdown,
    /// `reply` runs exactly once: with the answer, or when the session ends without one.
    Request {
        id: i64,
        method: Method,
        params: Value,
        reply: OnAnswer,
    },
    Cancel {
        id: i64,
    },
}

/// The answer owed to a server's `workspace/applyEdit`, sent exactly once: by `answer`, or as a
/// refusal when dropped unanswered.
pub(crate) struct EditReply {
    unanswered: Mutex<Option<(RequestId, mpsc::UnboundedSender<Message>)>>,
}

impl EditReply {
    pub(crate) fn new(id: RequestId, outgoing: mpsc::UnboundedSender<Message>) -> Self {
        Self { unanswered: Mutex::new(Some((id, outgoing))) }
    }

    /// Tells the server whether its edit was made; every call after the first does nothing.
    pub(crate) fn answer(&self, outcome: Result<(), String>) {
        let taken = self.unanswered.lock().unwrap_or_else(PoisonError::into_inner).take();
        let Some((id, outgoing)) = taken else { return };
        let result = ApplyWorkspaceEditResult {
            applied: outcome.is_ok(),
            failure_reason: outcome.err(),
            failed_change: None,
        };
        // A server that has gone away is owed nothing.
        let _ = outgoing.send(Message::answer::<ApplyWorkspaceEditRequest>(id, result));
    }
}

impl Drop for EditReply {
    fn drop(&mut self) {
        self.answer(Err("the editor never applied the edit".into()));
    }
}

/// A request's reply that answers `Disconnected` if it is dropped without having been called.
struct Owed {
    method: Method,
    reply: Option<OnAnswer>,
}

impl Owed {
    fn pay(mut self, answer: Answer) {
        if let Some(reply) = self.reply.take() {
            reply(answer);
        }
    }
}

impl Drop for Owed {
    fn drop(&mut self) {
        if let Some(reply) = self.reply.take() {
            reply(Err(RequestFailed::Disconnected { method: std::mem::take(&mut self.method) }));
        }
    }
}

/// Takes a server off the list however its session ends, panic included, and says so once.
struct ForgetOnDrop {
    key: ServerKey,
    id: SessionId,
    dispatch: DispatchBus,
    /// Unset when the session panicked before it could say how it ended.
    ended: Option<Ended>,
}

impl Drop for ForgetOnDrop {
    fn drop(&mut self) {
        server_states().remove(&self.key, self.id);
        self.dispatch.dispatch_event::<ServerStatusChanged>(());
        let ended = self
            .ended
            .take()
            .unwrap_or_else(|| Ended::Lost(Some("the connection to it panicked".into())));
        if let Some(notification) = ended.notification(&self.key.name) {
            self.dispatch.dispatch_event::<UserNotification>(notification);
        }
    }
}

/// Whether there is a file to run for `command`, run from `root`, executable or not.
fn is_installed(command: &str, root: &Path) -> bool {
    if command.contains('/') {
        return root.join(command).is_file();
    }
    let path = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&path).any(|dir| root.join(dir).join(command).is_file())
}

#[derive(Default, Debug)]
pub struct Servers {
    running: HashMap<ServerKey, mpsc::UnboundedSender<Outbound>>,
    /// Request ids, unique across every connection.
    next_id: i64,
    /// Numbers the sessions, so one that has been replaced can tell it is no longer current.
    next_session: u64,
}

impl Servers {
    /// Starts the server for `key` if it is not already running; `true` if one was spawned.
    pub fn ensure_started(
        &mut self,
        key: &ServerKey,
        config: &ServerConfig,
        dispatch: &DispatchBus,
        watcher: &FileWatcher,
    ) -> Result<bool, StartError> {
        // A closed channel is a session that has ended.
        if self.is_running(key) {
            return Ok(false);
        }
        self.running.remove(key);

        // `tokio::spawn` panics without a runtime; fail here instead.
        let handle = tokio::runtime::Handle::try_current().map_err(|_| StartError::NoRuntime)?;

        let mut child = Command::new(&config.command)
            .args(&config.args)
            .current_dir(&key.root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .map_err(|source| {
                let command = config.command.clone();
                // The error's kind does not say: a missing root is `NotFound` too.
                if is_installed(&command, &key.root) {
                    StartError::Spawn { command, source }
                } else {
                    StartError::NotInstalled { command }
                }
            })?;

        let (Some(stdin), Some(stdout), Some(stderr)) =
            (child.stdin.take(), child.stdout.take(), child.stderr.take())
        else {
            return Err(StartError::MissingPipes);
        };

        let connection = transport::spawn(stdout, stdin);
        transport::drain_stderr(key.name.clone(), stderr);

        self.next_session += 1;
        let id = SessionId(self.next_session);
        let (outbound_tx, outbound_rx) = mpsc::unbounded_channel();
        let session = Session::new(
            key.clone(),
            id,
            connection,
            outbound_rx,
            dispatch.clone(),
            watcher.clone(),
            config,
        );
        server_states().set(key.clone(), id, State::Starting);
        dispatch.dispatch_event::<ServerStatusChanged>(());
        handle.spawn(async move {
            let key = session.key.clone();
            let dispatch = session.dispatch.clone();
            // A panic anywhere in the session -- a reply closure runs plugin code -- would
            // otherwise leave this server listed forever, with every request waiting on it.
            let mut forget = ForgetOnDrop { key: key.clone(), id, dispatch, ended: None };
            let ended = forget.ended.insert(session.run().await);
            // `child` is held across the session so `kill_on_drop` cannot fire early.
            let exited = if *ended == Ended::AsAsked {
                tokio::time::timeout(WIND_DOWN, child.wait()).await.ok().and_then(Result::ok)
            } else {
                // Non-blocking: a crashed server may still have children holding the pipe.
                child.try_wait().ok().flatten()
            };
            match exited {
                Some(code) => tracing::warn!(server = %key.name, "exited: {code}"),
                None => tracing::warn!(server = %key.name, "connection closed"),
            }
        });

        self.running.insert(key.clone(), outbound_tx);
        Ok(true)
    }

    pub fn notify(&mut self, key: &ServerKey, notice: Notice) {
        self.send(key, Outbound::Notice(notice));
    }

    /// The id the next request will go out under.
    pub fn next_request_id(&mut self) -> i64 {
        // Past the ids each session reserves for the handshake and the wind-down.
        self.next_id += 1;
        self.next_id + SHUTDOWN_ID
    }

    /// Asks a running server `R` under `id`; `reply` runs exactly once.
    pub fn request<R: Request>(
        &mut self,
        key: &ServerKey,
        id: i64,
        params: &R::Params,
        reply: OnAnswer,
    ) {
        self.request_method(key, id, R::METHOD.as_str().into(), jsonrpc::to_wire(params), reply);
    }

    /// Asks `method`, which need not be one the protocol names.
    pub fn request_method(
        &mut self,
        key: &ServerKey,
        id: i64,
        method: Method,
        params: Value,
        reply: OnAnswer,
    ) {
        // Lost without an answer (a session that panicked, a request that reached a session as
        // it ended), the reply is still owed one.
        let owed = Owed { method: method.clone(), reply: Some(reply) };
        let reply: OnAnswer = Box::new(move |answer| owed.pay(answer));
        // Handed back, it is dropped, which answers it.
        let _ = self.send_back(key, Outbound::Request { id, method, params, reply });
    }

    /// Asks a server to wind down, and forgets it.
    pub fn shutdown(&mut self, key: &ServerKey) {
        if let Some(sender) = self.running.remove(key)
            && sender.send(Outbound::Shutdown).is_err()
        {
            tracing::debug!(server = key.name, "already gone at shutdown");
        }
    }

    pub fn cancel(&mut self, key: &ServerKey, id: i64) {
        self.send(key, Outbound::Cancel { id });
    }

    /// Sends to a running session, handing the message back when nobody took it.
    fn send_back(&mut self, key: &ServerKey, outbound: Outbound) -> Option<Outbound> {
        let Some(sender) = self.running.get(key) else {
            return Some(outbound);
        };
        match sender.send(outbound) {
            Ok(()) => None,
            Err(returned) => {
                tracing::warn!(server = key.name, "session ended; dropping the connection");
                self.running.remove(key);
                Some(returned.0)
            }
        }
    }

    /// Sends to a running session; `false` means there was nobody to take it.
    fn send(&mut self, key: &ServerKey, outbound: Outbound) -> bool {
        self.send_back(key, outbound).is_none()
    }

    /// Stands a connection up with no process behind it, for tests.
    #[cfg(test)]
    pub(crate) fn connect(&mut self, key: ServerKey) -> mpsc::UnboundedReceiver<Outbound> {
        let (sender, received) = mpsc::unbounded_channel();
        self.running.insert(key, sender);
        received
    }

    /// Whether `key` has a connection that is still open.
    pub(crate) fn is_running(&self, key: &ServerKey) -> bool {
        self.running.get(key).is_some_and(|sender| !sender.is_closed())
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.running.len()
    }

    #[cfg(test)]
    fn is_empty(&self) -> bool {
        self.running.is_empty()
    }
}

#[cfg(test)]
mod tests {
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
        assert!(
            !params.to_string().contains("fn main"),
            "the document itself never reached the wire"
        );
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
}
