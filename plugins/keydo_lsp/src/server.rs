//! Starting language servers and holding the connections.
//!
//! One process per (workspace root, server name), started the first time a buffer that needs
//! it is opened and shared by every later buffer. The connection is owned by a task; the
//! editor side holds only a channel, so nothing on the main loop ever waits on a server.

use std::collections::HashMap;
use std::path::Path;
use std::path::PathBuf;
use std::process::Stdio;

use keydo_core::notification::Notification;
use keydo_core::notification::UserNotification;
use serde_json::Value;
use serde_json::json;
use snafu::Snafu;
use tokio::process::Command;
use tokio::sync::mpsc;

use crate::config::ServerConfig;
use crate::courier::courier;
use crate::diagnostic::DiagnosticsPublished;
use crate::diagnostic::PublishDiagnosticsParams;
use crate::diagnostic::PublishedDiagnostics;
use crate::jsonrpc::Message;
use crate::jsonrpc::RequestId;
use crate::progress::ProgressParams;
use crate::progress::WorkDone;
use crate::status::ServerKey as StatusKey;
use crate::status::ServerStatusChanged;
use crate::status::State;
use crate::status::shared as status;
use crate::transport;
use crate::uri;

#[derive(Debug, Snafu)]
pub enum StartError {
    #[snafu(display("No tokio runtime to drive the server connection"))]
    NoRuntime,

    #[snafu(display("Spawning {command}: {source}"))]
    Spawn { command: String, source: std::io::Error },

    #[snafu(display("{command} started without the pipes we asked for"))]
    MissingPipes { command: String },
}

/// Identifies a running server. Two workspaces open at once each get their own process.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct ServerKey {
    root: PathBuf,
    name: String,
}

/// What the editor tells a server about a document. Full text on every change: the servers
/// we care about accept a rangeless change event as a whole-document replacement, and
/// incremental sync would need the *pre-edit* rope to turn char offsets into positions.
#[derive(Debug, Clone, PartialEq, Eq)]
// The shared prefix is the protocol's: these are `textDocument/did*` notifications.
#[allow(clippy::enum_variant_names)]
pub enum Notice {
    DidOpen { uri: String, language_id: String, version: i64, text: String },
    DidChange { uri: String, version: i64, text: String },
    DidSave { uri: String },
    DidClose { uri: String },
}

impl Notice {
    fn into_message(self) -> Message {
        match self {
            Self::DidOpen { uri, language_id, version, text } => Message::notification(
                "textDocument/didOpen",
                json!({
                    "textDocument": {
                        "uri": uri,
                        "languageId": language_id,
                        "version": version,
                        "text": text,
                    }
                }),
            ),
            Self::DidChange { uri, version, text } => Message::notification(
                "textDocument/didChange",
                json!({
                    "textDocument": { "uri": uri, "version": version },
                    "contentChanges": [{ "text": text }],
                }),
            ),
            Self::DidSave { uri } => Message::notification(
                "textDocument/didSave",
                json!({ "textDocument": { "uri": uri } }),
            ),
            Self::DidClose { uri } => Message::notification(
                "textDocument/didClose",
                json!({ "textDocument": { "uri": uri } }),
            ),
        }
    }
}

#[derive(Default)]
pub struct Servers {
    running: HashMap<ServerKey, mpsc::UnboundedSender<Notice>>,
}

impl Servers {
    /// Starts `name` for `root` if it is not already running. Returns whether a process was
    /// spawned, so callers can tell "already up" from "just started".
    pub fn ensure_started(
        &mut self,
        name: &str,
        config: &ServerConfig,
        root: &Path,
    ) -> Result<bool, StartError> {
        let key = ServerKey { root: root.to_path_buf(), name: name.to_string() };
        if self.running.contains_key(&key) {
            return Ok(false);
        }

        // Handlers run inside the daemon's runtime; if that ever stops being true, failing
        // here is better than the panic `tokio::spawn` would raise.
        let handle = tokio::runtime::Handle::try_current().map_err(|_| StartError::NoRuntime)?;

        let mut child = Command::new(&config.command)
            .args(&config.args)
            .current_dir(root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .map_err(|source| StartError::Spawn { command: config.command.clone(), source })?;

        let (Some(stdin), Some(stdout), Some(stderr)) =
            (child.stdin.take(), child.stdout.take(), child.stderr.take())
        else {
            return Err(StartError::MissingPipes { command: config.command.clone() });
        };

        let connection = transport::spawn(stdout, stdin);
        transport::drain_stderr(name.to_string(), stderr);

        let (notices_tx, notices_rx) = mpsc::unbounded_channel();
        let session = Session {
            name: name.to_string(),
            root: root.to_path_buf(),
            outgoing: connection.outgoing,
            incoming: connection.incoming,
            notices: notices_rx,
        };
        status()
            .set(StatusKey { name: name.to_string(), root: root.to_path_buf() }, State::Starting);
        courier().send::<UserNotification>(Notification::info(format!("{name}: starting")));
        let name_for_log = name.to_string();
        handle.spawn(async move {
            let key = session.status_key();
            session.run().await;
            status().remove(&key);
            // The server closed its output: it exited, or crashed. `child` is held across
            // the session so `kill_on_drop` cannot fire while the connection is live.
            match child.try_wait() {
                Ok(Some(status)) => tracing::warn!(server = %name_for_log, "exited: {status}"),
                _ => tracing::warn!(server = %name_for_log, "connection closed"),
            }
        });

        self.running.insert(key, notices_tx);
        Ok(true)
    }

    /// Hands `notice` to a running server. A closed channel means the session ended, so the
    /// entry is dropped and the next buffer that needs this server restarts it.
    pub fn notify(&mut self, name: &str, root: &Path, notice: Notice) {
        let key = ServerKey { root: root.to_path_buf(), name: name.to_string() };
        if let Some(sender) = self.running.get(&key)
            && sender.send(notice).is_err()
        {
            tracing::warn!(server = name, "session ended; dropping the connection");
            self.running.remove(&key);
        }
    }

    #[cfg(test)]
    fn is_running(&self, name: &str, root: &Path) -> bool {
        self.running.contains_key(&ServerKey { root: root.to_path_buf(), name: name.to_string() })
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

/// Owns one server connection for its lifetime.
struct Session {
    name: String,
    root: PathBuf,
    outgoing: mpsc::UnboundedSender<Message>,
    incoming: mpsc::UnboundedReceiver<Message>,
    notices: mpsc::UnboundedReceiver<Notice>,
}

const INITIALIZE_ID: i64 = 1;

impl Session {
    async fn run(mut self) {
        if self.outgoing.send(self.initialize_request()).is_err() {
            tracing::error!(server = %self.name, "connection closed before initialize was sent");
            return;
        }

        // A server may reject anything sent before `initialized`, and the editor opens the
        // buffer that started it before the handshake finishes — so hold notices until then.
        let mut queued: Vec<Notice> = Vec::new();
        let mut ready = false;

        loop {
            tokio::select! {
                message = self.incoming.recv() => {
                    let Some(message) = message else { break };
                    if self.handle(message, &mut ready, &mut queued).is_break() {
                        break;
                    }
                }
                notice = self.notices.recv() => {
                    // `None` means the editor dropped this server's handle: nothing more is
                    // coming, so shut the connection down.
                    let Some(notice) = notice else { break };
                    if ready {
                        let _ = self.outgoing.send(notice.into_message());
                    } else {
                        queued.push(notice);
                    }
                }
            }
        }
    }

    fn handle(
        &self,
        message: Message,
        ready: &mut bool,
        queued: &mut Vec<Notice>,
    ) -> std::ops::ControlFlow<()> {
        match message {
            Message::Response { id, result } if id == RequestId::Number(INITIALIZE_ID) => {
                match result {
                    Ok(_) => {
                        tracing::info!(
                            server = %self.name,
                            root = %self.root.display(),
                            "initialized"
                        );
                        self.set_state(State::Ready);
                        let _ = self.outgoing.send(Message::notification("initialized", json!({})));
                        *ready = true;
                        for notice in queued.drain(..) {
                            let _ = self.outgoing.send(notice.into_message());
                        }
                    }
                    Err(error) => {
                        tracing::error!(
                            server = %self.name,
                            "initialize failed: {}",
                            error.message
                        );
                        self.set_state(State::Failed(error.message.clone()));
                        return std::ops::ControlFlow::Break(());
                    }
                }
            }
            Message::Request { id, method, .. } if method == "window/workDoneProgress/create" => {
                // Consent to the server opening a progress stream. Refusing it here would
                // stop the `$/progress` notifications the statusline reads.
                let _ = self.outgoing.send(Message::ok(id, Value::Null));
            }
            Message::Request { id, method, .. } => {
                // Every server request needs an answer or the server blocks waiting. Until
                // the handled set grows, refuse by method-not-found rather than ignoring.
                tracing::debug!(server = %self.name, "unhandled server request: {method}");
                let _ = self.outgoing.send(Message::err(
                    id,
                    crate::jsonrpc::ResponseError {
                        code: -32601,
                        message: format!("{method} is not handled"),
                        data: None,
                    },
                ));
            }
            Message::Notification { method, params }
                if method == "textDocument/publishDiagnostics" =>
            {
                self.publish_diagnostics(params);
            }
            Message::Notification { method, params } if method == "$/progress" => {
                self.progress(params);
            }
            Message::Notification { method, .. } => {
                tracing::trace!(server = %self.name, "notification: {method}");
            }
            Message::Response { id, .. } => {
                tracing::debug!(server = %self.name, "response to unknown request {id}");
            }
        }
        std::ops::ControlFlow::Continue(())
    }

    /// Hands one publish over to the main loop. Positions stay in LSP coordinates: only the
    /// main loop knows which rope they should be resolved against.
    fn publish_diagnostics(&self, params: serde_json::Value) {
        let params: PublishDiagnosticsParams = match serde_json::from_value(params) {
            Ok(params) => params,
            Err(source) => {
                tracing::error!(server = %self.name, "malformed publishDiagnostics: {source}");
                return;
            }
        };
        let Some(path) = uri::to_path(&params.uri) else {
            tracing::debug!(server = %self.name, "diagnostics for a non-file uri: {}", params.uri);
            return;
        };
        courier().send::<DiagnosticsPublished>(PublishedDiagnostics {
            server: self.name.clone(),
            path,
            diagnostics: params.diagnostics,
        });
    }

    /// Record a lifecycle change in the shared map the statusline reads, and tell the user
    /// about the ones worth interrupting them for.
    fn set_state(&self, state: State) {
        let announce = match &state {
            State::Ready => Some(Notification::info(format!("{} ready", self.name))),
            State::Failed(reason) => {
                Some(Notification::error(format!("{} failed: {reason}", self.name)))
            }
            // Progress is continuous; the statusline carries it, a toast per tick would not.
            State::Starting | State::Busy { .. } => None,
        };
        status().set(self.status_key(), state);
        if let Some(notification) = announce {
            courier().send::<UserNotification>(notification);
        }
    }

    fn status_key(&self) -> StatusKey {
        StatusKey { name: self.name.clone(), root: self.root.clone() }
    }

    /// Fold one progress report into the server's state. A stream that ends puts the server
    /// back to ready, which is the only "done indexing" signal the protocol gives.
    fn progress(&self, params: Value) {
        let params: ProgressParams = match serde_json::from_value(params) {
            Ok(params) => params,
            Err(source) => {
                tracing::debug!(server = %self.name, "malformed $/progress: {source}");
                return;
            }
        };
        let Some(work) = params.work_done() else {
            return;
        };
        let state = match work {
            WorkDone::Begin { title, percentage, .. } => State::Busy { title, percentage },
            WorkDone::Report { percentage, .. } => {
                // A report names no title; keep the one `begin` set.
                match status().state_of(&self.status_key()) {
                    Some(State::Busy { title, .. }) => State::Busy { title, percentage },
                    _ => return,
                }
            }
            WorkDone::End { .. } => State::Ready,
        };
        // rust-analyzer reports once per proc-macro it loads, most of which land on the same
        // percentage. Each dispatch costs a full redraw, so only spend one on a real change.
        let key = self.status_key();
        if status().state_of(&key).as_ref() == Some(&state) {
            return;
        }
        status().set(key, state);
        // The statusline only redraws when something reaches the main loop.
        courier().send::<ServerStatusChanged>(());
    }

    fn initialize_request(&self) -> Message {
        Message::request(
            INITIALIZE_ID,
            "initialize",
            json!({
                "processId": std::process::id(),
                "rootUri": uri::from_path(&self.root),
                "capabilities": {
                    // Without this rust-analyzer stays silent through the minute it spends
                    // fetching metadata and indexing, and the editor looks broken.
                    "window": { "workDoneProgress": true },
                    "textDocument": {
                        "synchronization": { "didSave": true },
                    },
                },
                "clientInfo": { "name": "keydo" },
            }),
        )
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::Mutex;

    use keydo_core::dispatch::DispatchBus;
    use keydo_core::dispatch::DispatchMessage;
    use keydo_core::dispatch::DispatchSink;
    use keydo_core::event::Event;
    use keydo_core::window::WindowId;

    use super::*;

    /// Collects dispatched events so a test can assert on what reached the main loop.
    #[derive(Default)]
    struct Collector {
        events: Mutex<Vec<Event>>,
    }

    impl DispatchSink for Collector {
        fn dispatch(&self, _window_id: WindowId, message: DispatchMessage) {
            if let DispatchMessage::Event(event) = message {
                self.events.lock().expect("not poisoned").push(event);
            }
        }
    }

    /// The courier is process-global, so a test that asserts on what was delivered has to be
    /// the only one pointing it anywhere. Session tests hold this for their duration.
    static COURIER: Mutex<()> = Mutex::new(());

    fn take_courier() -> std::sync::MutexGuard<'static, ()> {
        COURIER.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Points the courier at a fresh collector, so a test reads only its own events.
    fn collector(window: WindowId) -> Arc<Collector> {
        let sink = Arc::new(Collector::default());
        courier().refresh(&DispatchBus::new(window, sink.clone()));
        sink
    }

    /// A session wired to channels instead of a process, plus the two ends a fake server
    /// needs: what the session sends, and what the session is told.
    struct Harness {
        notices: mpsc::UnboundedSender<Notice>,
        to_session: mpsc::UnboundedSender<Message>,
        from_session: mpsc::UnboundedReceiver<Message>,
        events: Arc<Collector>,
        key: StatusKey,
        _courier: std::sync::MutexGuard<'static, ()>,
    }

    fn harness() -> Harness {
        harness_named("fake", "/work")
    }

    /// Tests share the process-global status map, so each one takes its own (name, root).
    fn harness_named(name: &str, root: &str) -> Harness {
        let (outgoing, from_session) = mpsc::unbounded_channel();
        let (to_session, incoming) = mpsc::unbounded_channel();
        let (notices_tx, notices) = mpsc::unbounded_channel();
        let guard = take_courier();
        let events = collector(WINDOW.fetch_add(1, std::sync::atomic::Ordering::Relaxed));

        let key = StatusKey { name: name.to_string(), root: PathBuf::from(root) };
        tokio::spawn(
            Session {
                name: name.to_string(),
                root: PathBuf::from(root),
                outgoing,
                incoming,
                notices,
            }
            .run(),
        );

        Harness { notices: notices_tx, to_session, from_session, events, key, _courier: guard }
    }

    static WINDOW: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

    /// Waits for the session to reach `predicate`, so a test never races the task.
    async fn await_state(key: &StatusKey, predicate: impl Fn(&State) -> bool) -> State {
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            loop {
                if let Some(state) = status().state_of(key)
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

    /// The next message the session sends, or a panic if it stalls — a hang here would
    /// otherwise show up as a test that never finishes.
    async fn next(harness: &mut Harness) -> Message {
        tokio::time::timeout(std::time::Duration::from_secs(5), harness.from_session.recv())
            .await
            .expect("the session should answer within 5s")
            .expect("the session should not close its outgoing channel")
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
    async fn notices_wait_for_the_handshake_then_flush_in_order() {
        let mut harness = harness();
        let _initialize = next(&mut harness).await;

        // Both arrive before the server has answered: the editor does not wait on us.
        harness
            .notices
            .send(Notice::DidOpen {
                uri: "file:///work/a.rs".into(),
                language_id: "rust".into(),
                version: 1,
                text: "fn a() {}".into(),
            })
            .expect("session alive");
        harness
            .notices
            .send(Notice::DidChange {
                uri: "file:///work/a.rs".into(),
                version: 2,
                text: "fn ab() {}".into(),
            })
            .expect("session alive");

        harness.to_session.send(ok_response(INITIALIZE_ID)).expect("session alive");

        let Message::Notification { method, .. } = next(&mut harness).await else {
            panic!("initialized is a notification");
        };
        assert_eq!(method, "initialized", "nothing may precede the initialized notification");

        let Message::Notification { method, params } = next(&mut harness).await else {
            panic!("didOpen is a notification");
        };
        assert_eq!(method, "textDocument/didOpen");
        assert_eq!(params["textDocument"]["version"], 1);

        let Message::Notification { method, params } = next(&mut harness).await else {
            panic!("didChange is a notification");
        };
        assert_eq!(method, "textDocument/didChange");
        assert_eq!(params["textDocument"]["version"], 2, "queued notices keep their order");
    }

    #[tokio::test]
    async fn a_notice_after_the_handshake_goes_straight_out() {
        let mut harness = harness();
        let _initialize = next(&mut harness).await;
        harness.to_session.send(ok_response(INITIALIZE_ID)).expect("session alive");
        let _initialized = next(&mut harness).await;

        harness
            .notices
            .send(Notice::DidSave { uri: "file:///work/a.rs".into() })
            .expect("session alive");

        let Message::Notification { method, .. } = next(&mut harness).await else {
            panic!("didSave is a notification");
        };
        assert_eq!(method, "textDocument/didSave");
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

        // Nothing comes back over the wire, so poll the collector instead. Other events
        // (the readiness toast) share the bus, so pick out the one under test.
        let published = tokio::time::timeout(std::time::Duration::from_secs(5), async {
            loop {
                let found =
                    harness.events.events.lock().expect("not poisoned").iter().position(|event| {
                        event.payload.downcast_ref::<PublishedDiagnostics>().is_some()
                    });
                if let Some(index) = found {
                    return harness.events.events.lock().expect("not poisoned").remove(index);
                }
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("a DiagnosticsPublished event within 5s");

        let payload = published
            .payload
            .downcast_ref::<PublishedDiagnostics>()
            .expect("the payload is PublishedDiagnostics");
        assert_eq!(payload.server, "fake");
        assert_eq!(payload.path, PathBuf::from("/work/a.rs"));
        assert_eq!(payload.diagnostics.len(), 1);
        assert_eq!(payload.diagnostics[0].message, "cannot find value `a`");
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

    #[tokio::test]
    async fn a_failed_initialize_ends_the_session() {
        let mut harness = harness();
        let _initialize = next(&mut harness).await;

        harness
            .to_session
            .send(Message::err(
                RequestId::Number(INITIALIZE_ID),
                crate::jsonrpc::ResponseError {
                    code: -32603,
                    message: "no workspace".into(),
                    data: None,
                },
            ))
            .expect("session alive");

        assert!(
            harness.from_session.recv().await.is_none(),
            "the session drops its sender rather than sending initialized"
        );
    }

    #[tokio::test]
    async fn a_missing_binary_reports_rather_than_panicking() {
        let mut servers = Servers::default();
        let config = ServerConfig {
            command: "keydo-no-such-language-server".into(),
            args: Vec::new(),
            roots: Vec::new(),
        };
        let result = servers.ensure_started("missing", &config, Path::new("."));
        assert!(matches!(result, Err(StartError::Spawn { .. })));
        assert!(servers.is_empty(), "a server that failed to spawn is not recorded as running");
    }

    #[tokio::test]
    async fn a_second_buffer_reuses_the_running_server() {
        // `cat` never answers initialize, which is fine: this is about the start bookkeeping.
        let mut servers = Servers::default();
        let config = ServerConfig { command: "cat".into(), args: Vec::new(), roots: Vec::new() };
        let root = Path::new(".");

        assert!(servers.ensure_started("cat", &config, root).expect("first start"));
        assert!(!servers.ensure_started("cat", &config, root).expect("second start"));
        assert_eq!(servers.len(), 1);
        assert!(servers.is_running("cat", root));
    }

    #[tokio::test]
    async fn the_handshake_marks_the_server_ready() {
        let mut harness = harness_named("ready-test", "/ready");
        let _initialize = next(&mut harness).await;
        harness.to_session.send(ok_response(INITIALIZE_ID)).expect("session alive");

        assert_eq!(await_state(&harness.key, |state| *state == State::Ready).await, State::Ready);
    }

    #[tokio::test]
    async fn a_failed_handshake_is_reported_with_its_reason() {
        let mut harness = harness_named("failed-test", "/failed");
        let _initialize = next(&mut harness).await;
        harness
            .to_session
            .send(Message::err(
                RequestId::Number(INITIALIZE_ID),
                crate::jsonrpc::ResponseError {
                    code: -32603,
                    message: "no workspace".into(),
                    data: None,
                },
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
        await_state(&harness.key, |state| *state == State::Ready).await;

        let progress = |value: serde_json::Value| {
            Message::notification("$/progress", json!({ "token": "t", "value": value }))
        };

        harness
            .to_session
            .send(progress(json!({ "kind": "begin", "title": "Indexing", "percentage": 0 })))
            .expect("session alive");
        let state = await_state(&harness.key, |state| matches!(state, State::Busy { .. })).await;
        assert_eq!(state, State::Busy { title: "Indexing".into(), percentage: Some(0) });

        // A report names no title; the one `begin` set has to survive it.
        harness
            .to_session
            .send(progress(json!({ "kind": "report", "percentage": 60 })))
            .expect("session alive");
        let state = await_state(&harness.key, |state| {
            matches!(state, State::Busy { percentage: Some(60), .. })
        })
        .await;
        assert_eq!(state, State::Busy { title: "Indexing".into(), percentage: Some(60) });

        harness.to_session.send(progress(json!({ "kind": "end" }))).expect("session alive");
        assert_eq!(await_state(&harness.key, |state| *state == State::Ready).await, State::Ready);
    }

    #[tokio::test]
    async fn a_progress_create_request_is_granted_not_refused() {
        // Refusing this is how a client accidentally silences every `$/progress` that follows.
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

    #[test]
    fn did_change_carries_the_whole_document_as_one_rangeless_edit() {
        let notice = Notice::DidChange {
            uri: "file:///a.rs".into(),
            version: 7,
            text: "fn main() {}".into(),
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
}
