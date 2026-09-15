//! Starting language servers and holding the connections.
//!
//! One process per (workspace root, server name), started the first time a buffer that needs
//! it is opened and shared by every later buffer. The connection is owned by a task; the
//! editor side holds only a channel, so nothing on the main loop ever waits on a server.

use std::collections::HashMap;
use std::ops::ControlFlow;
use std::process::Stdio;
use std::time::Duration;

use keydo_core::dispatch::DispatchBus;
use keydo_core::notification::Notification;
use keydo_core::notification::UserNotification;
use serde::Deserialize;
use serde_json::Value;
use serde_json::json;
use snafu::Snafu;
use tokio::process::Command;
use tokio::sync::mpsc;

use crate::capabilities::Capabilities;
use crate::capabilities::LearnedCapabilities;
use crate::capabilities::ServerCapabilities;
use crate::config::ServerConfig;
use crate::diagnostic::DiagnosticsPublished;
use crate::diagnostic::DiagnosticsStale;
use crate::diagnostic::PublishDiagnosticsParams;
use crate::diagnostic::PublishedDiagnostics;
use crate::diagnostic::StaleDiagnostics;
use crate::jsonrpc::Message;
use crate::jsonrpc::RequestId;
use crate::jsonrpc::ResponseError;
use crate::progress::ProgressParams;
use crate::progress::ProgressToken;
use crate::progress::WorkDone;
use crate::status::Activity;
use crate::status::ServerKey;
use crate::status::ServerStatusChanged;
use crate::status::SessionId;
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

/// What the editor tells a server about a document. Full text on every change: a rangeless
/// change event is a whole-document replacement, and incremental sync would need the
/// *pre-edit* rope to turn char offsets into positions.
#[derive(Debug, Clone, PartialEq, Eq)]
#[allow(
    clippy::enum_variant_names,
    reason = "the shared prefix is the protocol's: these are `textDocument/did*` notifications"
)]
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

pub type Answer = Result<Value, RequestFailed>;

#[derive(Debug, Snafu)]
pub enum RequestFailed {
    #[snafu(display("{method} failed: {message}"))]
    Server {
        method: &'static str,
        /// The JSON-RPC error code; two of them mean "ask me again" rather than "that did not
        /// work" — see [`RequestFailed::worth_asking_again`].
        code: i64,
        message: String,
    },
    #[snafu(display("{method} was dropped: the server connection ended"))]
    Disconnected { method: &'static str },
    /// Superseded by a newer question. Nothing is wrong, and nobody needs telling.
    #[snafu(display("superseded"))]
    Cancelled,
}

/// `ContentModified`: the document changed under the request, so the answer would have been
/// about text that no longer exists.
const CONTENT_MODIFIED: i64 = -32801;
/// `ServerCancelled`: the server gave up on this one, and says so expecting to be asked again.
const SERVER_CANCELLED: i64 = -32802;

impl RequestFailed {
    /// Whether the protocol says to re-send this request rather than treat it as an answer.
    ///
    /// rust-analyzer returns both codes throughout the minute it spends indexing, which is
    /// exactly when a question is most likely to be asked.
    pub fn worth_asking_again(&self) -> bool {
        matches!(self, Self::Server { code: CONTENT_MODIFIED | SERVER_CANCELLED, .. })
    }
}

/// Runs when a request is answered, on the task that owns the connection — so its job is to
/// get the answer onto the main loop, via the session's [`DispatchBus`].
pub type OnAnswer = Box<dyn FnOnce(Answer) + Send>;

pub enum Outbound {
    Notice(Notice),
    /// Ask the server to wind down. It answers, and then gets `exit`.
    Shutdown,
    /// The id is allocated before sending so the caller can cancel it. `reply` runs when the
    /// answer arrives, or when the session ends without one — never not at all.
    Request {
        id: i64,
        method: &'static str,
        params: Value,
        reply: OnAnswer,
    },
    Cancel {
        id: i64,
    },
}

#[derive(Default)]
pub struct Servers {
    running: HashMap<ServerKey, mpsc::UnboundedSender<Outbound>>,
    /// Request ids, unique across every connection — the protocol needs only per-connection.
    next_id: i64,
    /// Numbers the sessions, so one that has been replaced can tell it is no longer current.
    next_session: u64,
}

impl Servers {
    /// Starts `name` for `root` if it is not already running. Returns whether a process was
    /// spawned, so callers can tell "already up" from "just started".
    pub fn ensure_started(
        &mut self,
        key: &ServerKey,
        config: &ServerConfig,
        dispatch: &DispatchBus,
    ) -> Result<bool, StartError> {
        // A closed channel is a session that has ended. Reading that as "already up" would
        // hand every later notice to a connection that is gone.
        if self.running.get(key).is_some_and(|sender| !sender.is_closed()) {
            return Ok(false);
        }
        self.running.remove(key);

        // Handlers run inside the daemon's runtime. If that ever stops being true, failing
        // here beats the panic `tokio::spawn` would raise.
        let handle = tokio::runtime::Handle::try_current().map_err(|_| StartError::NoRuntime)?;

        let mut child = Command::new(&config.command)
            .args(&config.args)
            .current_dir(&key.root)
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
            config.initialization_options(),
        );
        status().set(key.clone(), id, State::Starting);
        dispatch.dispatch_event::<ServerStatusChanged>(());
        handle.spawn(async move {
            let key = session.key.clone();
            let dispatch = session.dispatch.clone();
            let ended = session.run().await;
            // A server that goes away unasked leaves hover and goto quiet and the statusline
            // empty, with only a log line to explain it. One that already reported why it
            // failed needs no second announcement.
            if ended == Ended::Unexpectedly {
                dispatch.dispatch_event::<UserNotification>(Notification::error(format!(
                    "{}: connection closed",
                    key.name
                )));
            }
            status().remove(&key, id);
            // The statusline and the panel read that map, and only a message reaching the main
            // loop redraws them.
            dispatch.dispatch_event::<ServerStatusChanged>(());
            // `child` is held across the session so `kill_on_drop` cannot fire while the
            // connection is live. A server asked to wind down has only had `exit` queued by
            // now, so waiting is what lets it actually run.
            let exited = if ended == Ended::AsAsked {
                tokio::time::timeout(WIND_DOWN, child.wait()).await.ok().and_then(Result::ok)
            } else {
                // The server closed its output: it exited, or crashed. Non-blocking, because a
                // crashed server may still have children holding the pipe.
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

    /// Asks a running server something under `id`, from [`next_request_id`](Self::next_request_id).
    ///
    /// `reply` runs when the server answers, or with [`RequestFailed::Disconnected`] when the
    /// connection ends first. `false` means no such server is running, and then it never runs
    /// at all — the caller has nothing outstanding to wait for.
    /// The id the next request will go out under.
    ///
    /// Taken before the request is built, because the reply can run as soon as it is sent and
    /// a caller that keeps track of what it asked needs to know the id inside its own callback.
    pub fn next_request_id(&mut self) -> i64 {
        // Past the ids each session reserves for the handshake and the wind-down.
        self.next_id += 1;
        self.next_id + SHUTDOWN_ID
    }

    pub fn request(
        &mut self,
        key: &ServerKey,
        id: i64,
        method: &'static str,
        params: Value,
        reply: OnAnswer,
    ) -> bool {
        self.send(key, Outbound::Request { id, method, params, reply })
    }

    /// Asks a server to wind down, and forgets it. One that does not answer is killed when its
    /// process handle drops.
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

    /// A closed channel means the session ended, so the entry is dropped and the next buffer
    /// that needs this server restarts it.
    fn send(&mut self, key: &ServerKey, outbound: Outbound) -> bool {
        let Some(sender) = self.running.get(key) else {
            return false;
        };
        if sender.send(outbound).is_err() {
            tracing::warn!(server = key.name, "session ended; dropping the connection");
            self.running.remove(key);
            return false;
        }
        true
    }

    /// Stands a connection up with no process behind it, so a test can read what the editor
    /// sends a server.
    #[cfg(test)]
    pub(crate) fn connect(&mut self, key: ServerKey) -> mpsc::UnboundedReceiver<Outbound> {
        let (sender, received) = mpsc::unbounded_channel();
        self.running.insert(key, sender);
        received
    }

    #[cfg(test)]
    pub(crate) fn is_running(&self, key: &ServerKey) -> bool {
        self.running.contains_key(key)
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

/// Sleeps until `deadline`, or forever when there is none — a select arm that must not fire.
async fn wait_until(deadline: Option<tokio::time::Instant>) {
    match deadline {
        Some(at) => tokio::time::sleep_until(at).await,
        None => std::future::pending().await,
    }
}

/// Owns one server connection for its lifetime.
struct Session {
    key: ServerKey,
    /// Which run of this server this is. Only an entry still naming it is this session's to
    /// clear, because a wind-down and a restart overlap.
    session: SessionId,
    outgoing: mpsc::UnboundedSender<Message>,
    incoming: mpsc::UnboundedReceiver<Message>,
    outgoing_queue: mpsc::UnboundedReceiver<Outbound>,
    /// Gets results to the editor. Names no window, so it keeps working for as long as the
    /// server does — and a session outlives any one window.
    dispatch: DispatchBus,
    /// The handshake is answered; notices can go out instead of waiting.
    handshaken: bool,
    /// Requests that arrived before the handshake — a server may reject anything sent before
    /// `initialized`, and the editor asks its first question well before then. Notices stay
    /// out of here: `documents` already holds what each one says, so a server that never
    /// answers `initialize` cannot accumulate a copy of every keystroke.
    queued: Vec<Outbound>,
    /// Requests sent and not yet answered, by id. Every one of these is called exactly once:
    /// with the server's answer, or with a failure when the session ends.
    pending: HashMap<i64, (&'static str, OnAnswer)>,
    /// What the server said it can do, read from the handshake. Checked before asking, so a
    /// feature a server never offered fails as "not offered" rather than as a protocol error.
    capabilities: Capabilities,
    /// A `shutdown` has gone out, so the answer to it means "now send `exit`".
    shutting_down: bool,
    /// This session already told the user why it failed, so its ending is not a surprise to
    /// announce a second time.
    reported_failure: bool,
    /// When to stop waiting for that answer. A server that neither replies nor closes its
    /// output would otherwise hold this task — and with it the process handle whose drop is
    /// what kills the server — for as long as the editor runs.
    wind_down_by: Option<tokio::time::Instant>,
    /// This server sends `experimental/serverStatus`, so it — rather than the end of a
    /// progress stream — says when loading is over.
    reports_status: bool,
    /// The server has said every queued task is done. Only `experimental/serverStatus` sets
    /// this, and it is what tells a stream that ends afterwards — a check, a reload — apart
    /// from the ones that run while loading.
    quiescent: bool,
    /// The `$/progress` streams in flight, oldest first, each under the token the server gave
    /// it. Several run at once — gopls sets up the workspace while it loads packages — and
    /// folding them into one state would make the first `end` look like the end of all of
    /// them.
    progress: Vec<(ProgressToken, Activity)>,
    /// What each open document currently holds, as last sent. Kept so the documents can be
    /// announced again once the server is finally able to analyse them.
    documents: HashMap<String, OpenDocument>,
    /// The server's own settings, sent once with the handshake.
    initialization_options: Option<Value>,
}

/// One document the server has been told about.
#[derive(Clone)]
struct OpenDocument {
    language_id: String,
    version: i64,
    text: String,
}

const INITIALIZE_ID: i64 = 1;
const SHUTDOWN_ID: i64 = 2;

/// How long a server asked to wind down gets to exit before its process handle drops and
/// kills it. Long enough to flush caches, short enough that one ignoring `exit` is not left
/// sitting around; nothing waits on this but the session's own task.
const WIND_DOWN: Duration = Duration::from_secs(2);

enum Event {
    Received(Message),
    ToSend(Outbound),
}

/// rust-analyzer's `experimental/serverStatus` payload.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ServerStatus {
    /// `"ok"`, `"warning"` or `"error"`.
    health: String,
    /// Every queued task is done: an answer now is a real answer.
    quiescent: bool,
    message: Option<String>,
}

/// Why a session stopped, which decides whether the user hears about it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ended {
    /// The session reported why it failed, so its ending needs no second announcement.
    Failed,
    AsAsked,
    Unexpectedly,
}

impl Session {
    fn new(
        key: ServerKey,
        session: SessionId,
        connection: transport::Transport,
        outgoing_queue: mpsc::UnboundedReceiver<Outbound>,
        dispatch: DispatchBus,
        initialization_options: Option<Value>,
    ) -> Self {
        Self {
            key,
            session,
            outgoing: connection.outgoing,
            incoming: connection.incoming,
            outgoing_queue,
            dispatch,
            initialization_options,
            handshaken: false,
            queued: Vec::new(),
            pending: HashMap::new(),
            capabilities: Capabilities::default(),
            shutting_down: false,
            reported_failure: false,
            wind_down_by: None,
            reports_status: false,
            quiescent: false,
            progress: Vec::new(),
            documents: HashMap::new(),
        }
    }

    async fn run(mut self) -> Ended {
        if self.outgoing.send(self.initialize_request()).is_err() {
            tracing::error!(server = %self.key.name, "connection closed before initialize was sent");
            return Ended::Unexpectedly;
        }

        loop {
            // Both arms borrow `self`, so the select only picks what happened; handling it
            // runs after, where the whole session is reachable.
            let deadline = self.wind_down_by;
            let next = tokio::select! {
                message = self.incoming.recv() => message.map(Event::Received),
                // Once `shutdown` has gone out the editor has already dropped its handle, so
                // the closed queue is expected rather than a reason to stop waiting for the
                // answer that ends the session properly.
                outbound = self.outgoing_queue.recv(), if !self.shutting_down => {
                    outbound.map(Event::ToSend)
                }
                () = wait_until(deadline) => {
                    tracing::warn!(server = %self.key.name, "no answer to shutdown; giving up");
                    None
                }
            };
            // `None` from either side means that end is gone: the connection is done.
            let Some(next) = next else { break };
            match next {
                Event::Received(message) => {
                    if self.handle(message).is_break() {
                        break;
                    }
                }
                Event::ToSend(outbound) => self.send(outbound),
            }
        }
        self.abandon_pending();
        match (self.shutting_down, self.reported_failure) {
            (true, _) => Ended::AsAsked,
            (false, true) => Ended::Failed,
            (false, false) => Ended::Unexpectedly,
        }
    }

    /// Sends something, or holds it until the handshake comes back.
    fn send(&mut self, outbound: Outbound) {
        match outbound {
            // Never held: a buffer closed in the second before `initialize` comes back still
            // asked for a wind-down, and queuing it ends the session as a surprise the user is
            // shown an error about instead.
            Outbound::Shutdown => self.write(Outbound::Shutdown),
            Outbound::Notice(notice) => {
                if !self.wants_documents() {
                    return;
                }
                self.remember(&notice);
                // Before the handshake `remember` is the whole of it; the documents are
                // announced from what it recorded.
                if self.handshaken {
                    self.write(Outbound::Notice(notice));
                }
            }
            outbound if self.handshaken => self.write(outbound),
            outbound => self.queued.push(outbound),
        }
    }

    /// Puts one thing on the wire, registering a request so its answer can be matched back.
    fn write(&mut self, outbound: Outbound) {
        let message = match outbound {
            Outbound::Notice(notice) => notice.into_message(),
            Outbound::Request { id, method, params, reply } => {
                self.pending.insert(id, (method, reply));
                Message::request(id, method, params)
            }
            Outbound::Shutdown => {
                // The protocol asks for `shutdown`, an answer, then `exit` — which is what
                // gives a server with caches to flush the chance to do it.
                self.shutting_down = true;
                self.wind_down_by = Some(tokio::time::Instant::now() + WIND_DOWN);
                Message::request(SHUTDOWN_ID, "shutdown", Value::Null)
            }
            Outbound::Cancel { id } => {
                // Stop matching the answer: the server may already have sent one, and may
                // answer the cancellation itself with an error.
                if let Some((_, reply)) = self.pending.remove(&id) {
                    reply(Err(RequestFailed::Cancelled));
                }
                Message::notification("$/cancelRequest", json!({ "id": id }))
            }
        };
        let _ = self.outgoing.send(message);
    }

    /// Fails everything still waiting. A reply that never runs is a caller that waits forever.
    ///
    /// A wind-down the editor asked for fails them as cancelled rather than disconnected: the
    /// user closed the last buffer, and being told that hover "was dropped" for it is noise
    /// about something that went right.
    fn abandon_pending(&mut self) {
        let failure = |method| {
            if self.shutting_down {
                RequestFailed::Cancelled
            } else {
                RequestFailed::Disconnected { method }
            }
        };
        for (method, reply) in std::mem::take(&mut self.pending).into_values() {
            reply(Err(failure(method)));
        }
        // A request that never went out is owed the same answer: held back for a handshake
        // that never came, or still on its way in when the server closed its output.
        let mut unsent = std::mem::take(&mut self.queued);
        while let Ok(outbound) = self.outgoing_queue.try_recv() {
            unsent.push(outbound);
        }
        for outbound in unsent {
            if let Outbound::Request { method, reply, .. } = outbound {
                reply(Err(failure(method)));
            }
        }
    }

    /// Whether the server takes document notifications at all.
    ///
    /// One that does not was never told any document exists, so every notice about one — a
    /// save included — names nothing it holds. The `save` options are deliberately not read
    /// beyond that: a server declaring its sync as a bare kind rather than an options object
    /// says nothing about saves, and reading that as "no" would stop the `didSave` that makes
    /// rust-analyzer run `cargo check`.
    fn wants_documents(&self) -> bool {
        self.capabilities.wants_changes
    }

    /// Tracks what the server has been told each document holds.
    fn remember(&mut self, notice: &Notice) {
        match notice {
            Notice::DidOpen { uri, language_id, version, text } => {
                self.documents.insert(
                    uri.clone(),
                    OpenDocument {
                        language_id: language_id.clone(),
                        version: *version,
                        text: text.clone(),
                    },
                );
            }
            Notice::DidChange { uri, version, text } => {
                if let Some(document) = self.documents.get_mut(uri) {
                    document.version = *version;
                    document.text = text.clone();
                }
            }
            Notice::DidClose { uri } => {
                self.documents.remove(uri);
            }
            Notice::DidSave { .. } => {}
        }
    }

    /// Closes and reopens every document the server holds.
    ///
    /// rust-analyzer publishes a file's diagnostics when it analyses it, and an edit landing
    /// while it is still loading is taken into the document but never published — the
    /// analysis that would have said so was superseded by the load finishing. Nothing prompts
    /// another, so the error stays invisible until the next keystroke.
    fn reannounce_documents(&self) {
        if self.documents.is_empty() {
            return;
        }
        tracing::debug!(
            server = %self.key.name,
            "re-announcing {} document(s) now the server is ready",
            self.documents.len()
        );
        for (uri, document) in &self.documents {
            let _ = self.outgoing.send(Notice::DidClose { uri: uri.clone() }.into_message());
            let _ = self.outgoing.send(did_open(uri, document));
        }
    }

    /// Tells the server about every document the editor opened before the handshake came back:
    /// one `didOpen` each, at the text it ended up holding however many keystrokes went into it
    /// while the server was starting.
    fn announce_documents(&self) {
        for (uri, document) in &self.documents {
            let _ = self.outgoing.send(did_open(uri, document));
        }
    }

    fn handle(&mut self, message: Message) -> ControlFlow<()> {
        match message {
            Message::Response { id, result } if id == RequestId::Number(INITIALIZE_ID) => {
                match result {
                    Ok(result) => {
                        self.capabilities = Capabilities::from_initialize(&result);
                        self.dispatch.dispatch_event::<ServerCapabilities>(LearnedCapabilities {
                            server: self.key.name.clone(),
                            root: self.key.root.clone(),
                            capabilities: self.capabilities.clone(),
                        });
                        tracing::info!(
                            server = %self.key.name,
                            root = %self.key.root.display(),
                            "initialized"
                        );
                        // Answering `initialize` is not being ready; it is being reachable.
                        self.set_state(State::Loading { activity: None });
                        let _ = self.outgoing.send(Message::notification("initialized", json!({})));
                        self.handshaken = true;
                        self.announce_documents();
                        for outbound in std::mem::take(&mut self.queued) {
                            self.write(outbound);
                        }
                    }
                    Err(error) => {
                        tracing::error!(
                            server = %self.key.name,
                            "initialize failed: {}",
                            error.message
                        );
                        self.set_state(State::Failed(error.message.clone()));
                        return ControlFlow::Break(());
                    }
                }
            }
            Message::Request { id, method, .. } if method == "workspace/diagnostic/refresh" => {
                // "Ask me again": what the server has may have changed for reasons the editor
                // never saw, like a dependency being rebuilt. Answering is the whole contract —
                // the asking happens on the editor's own schedule.
                let _ = self.outgoing.send(Message::ok(id, Value::Null));
                self.dispatch.dispatch_event::<DiagnosticsStale>(StaleDiagnostics {
                    server: self.key.name.clone(),
                    root: self.key.root.clone(),
                });
            }
            Message::Request { id, method, .. } if method == "window/workDoneProgress/create" => {
                // Consent to the server opening a progress stream. Refusing silences every
                // `$/progress` notification the statusline reads.
                let _ = self.outgoing.send(Message::ok(id, Value::Null));
            }
            Message::Request { id, method, .. } => {
                // A server request left unanswered blocks the server, so refuse rather than
                // ignore.
                tracing::debug!(server = %self.key.name, "unhandled server request: {method}");
                let _ = self.outgoing.send(Message::err(
                    id,
                    ResponseError {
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
            Message::Notification { method, params } if method == "experimental/serverStatus" => {
                self.server_status(params);
            }
            Message::Notification { method, .. } => {
                tracing::trace!(server = %self.key.name, "notification: {method}");
            }
            Message::Response { id, result } => {
                // Every id this client mints is a number, but a server may echo it back as a
                // string, which the protocol allows and this would otherwise not recognise.
                let Some(id) = id.as_number() else {
                    tracing::debug!(server = %self.key.name, "response to unknown request {id}");
                    return ControlFlow::Continue(());
                };
                if id == SHUTDOWN_ID && self.shutting_down {
                    let _ = self.outgoing.send(Message::notification("exit", Value::Null));
                    return ControlFlow::Break(());
                }
                let Some((method, reply)) = self.pending.remove(&id) else {
                    tracing::debug!(server = %self.key.name, "response to unknown request {id}");
                    return ControlFlow::Continue(());
                };
                reply(result.map_err(|error| RequestFailed::Server {
                    method,
                    code: error.code,
                    message: error.message,
                }));
            }
        }
        ControlFlow::Continue(())
    }

    /// Hands one publish over to the main loop. Positions stay in LSP coordinates: only the
    /// main loop knows which rope they should be resolved against.
    fn publish_diagnostics(&self, params: Value) {
        let params: PublishDiagnosticsParams = match serde_json::from_value(params) {
            Ok(params) => params,
            Err(source) => {
                tracing::error!(server = %self.key.name, "malformed publishDiagnostics: {source}");
                return;
            }
        };
        let Some(path) = uri::to_path(&params.uri) else {
            tracing::debug!(server = %self.key.name, "diagnostics for a non-file uri: {}", params.uri);
            return;
        };
        self.dispatch.dispatch_event::<DiagnosticsPublished>(PublishedDiagnostics {
            server: self.key.clone(),
            path,
            diagnostics: params.diagnostics,
            version: params.version,
        });
    }

    /// Record a lifecycle change in the shared map the statusline reads, tell the main loop so
    /// it redraws, and tell the user about the ones worth interrupting them for.
    ///
    /// The redraw is not optional: the statusline and the loading panel both read that map,
    /// and nothing but a message reaching the main loop re-renders them. A state change that
    /// does not dispatch is one the user does not see until they next press a key.
    fn set_state(&mut self, state: State) {
        if matches!(state, State::Failed(_)) {
            self.reported_failure = true;
        }
        let announce = match &state {
            State::Failed(reason) => {
                Some(Notification::error(format!("{} failed: {reason}", self.key.name)))
            }
            // The loading panel reports these by disappearing; only a failure needs a toast.
            State::Ready | State::Starting | State::Loading { .. } => None,
        };
        status().set(self.key.clone(), self.session, state);
        self.dispatch.dispatch_event::<ServerStatusChanged>(());
        if let Some(notification) = announce {
            self.dispatch.dispatch_event::<UserNotification>(notification);
        }
    }

    /// Fold one progress report into the server's state. The stream still running is what the
    /// panel shows, so the first `end` does not read as the end of all of them.
    fn progress(&mut self, params: Value) {
        let params: ProgressParams = match serde_json::from_value(params) {
            Ok(params) => params,
            Err(source) => {
                tracing::debug!(server = %self.key.name, "malformed $/progress: {source}");
                return;
            }
        };
        let Some(work) = params.work_done() else {
            return;
        };
        let live = self.progress.iter().position(|(token, _)| *token == params.token);
        match work {
            WorkDone::Begin { title, percentage } => {
                let activity = Activity { title, percentage };
                match live {
                    Some(index) => self.progress[index].1 = activity,
                    None => self.progress.push((params.token, activity)),
                }
            }
            // A report names no title; keep the one its own `begin` set.
            WorkDone::Report { percentage } => {
                let Some(index) = live else { return };
                self.progress[index].1.percentage = percentage;
            }
            WorkDone::End {} => {
                let Some(index) = live else { return };
                self.progress.remove(index);
            }
        }
        // A server that reported an error stays failed until it says otherwise. Progress
        // knows nothing about health, so recomputing from it would clear the failure — and
        // announce it again the next time the server repeated it.
        if matches!(status().state_of(&self.key), Some(State::Failed(_))) {
            return;
        }
        let state = match self.current_activity() {
            Some(activity) => State::Loading { activity: Some(activity) },
            // Every stream has ended, which is the end of loading only for a server with no
            // better way to say so; rust-analyzer waits for its own quiescence signal. Once
            // that has arrived the opposite holds — a stream is then a check or a reload on an
            // already-ready server, and quiescence will not change again to rescue it, so
            // parking it in `Loading` would leave the panel up for good after a save.
            None if self.reports_status && !self.quiescent => State::Loading { activity: None },
            None => State::Ready,
        };
        // rust-analyzer reports once per proc-macro it loads, most landing on the same
        // percentage. Each dispatch costs a full redraw, so only spend one on a real change.
        if status().state_of(&self.key).as_ref() == Some(&state) {
            return;
        }
        self.set_state(state);
    }

    /// Fold rust-analyzer's own readiness signal into the server's state.
    ///
    /// `quiescent` is what no standard message says: the queued work is done, so an answer now
    /// is a real answer. It arrives again whenever that stops being true, which is how a later
    /// cache prime or metadata reload puts the indicator back.
    fn server_status(&mut self, params: Value) {
        let status_report: ServerStatus = match serde_json::from_value(params) {
            Ok(report) => report,
            Err(source) => {
                tracing::debug!(server = %self.key.name, "malformed serverStatus: {source}");
                return;
            }
        };
        self.reports_status = true;
        self.quiescent = status_report.quiescent;

        let state = match (status_report.health.as_str(), status_report.quiescent) {
            ("error", _) => State::Failed(
                status_report.message.unwrap_or_else(|| "server reported an error".to_string()),
            ),
            (_, true) => State::Ready,
            (_, false) => State::Loading { activity: self.current_activity() },
        };
        if status().state_of(&self.key).as_ref() == Some(&state) {
            return;
        }
        let became_ready = state == State::Ready;
        self.set_state(state);
        // A pull server gets asked; one that only pushes gets the documents handed back,
        // because nothing else would prompt it to look again.
        if became_ready && !self.capabilities.pull_diagnostics {
            self.reannounce_documents();
        }
    }

    fn current_activity(&self) -> Option<Activity> {
        self.progress.last().map(|(_, activity)| activity.clone())
    }

    fn initialize_request(&self) -> Message {
        let mut params = json!({
            "processId": std::process::id(),
            "rootUri": uri::from_path(&self.key.root),
            "capabilities": {
                "workspace": {
                    // Lets a server say "ask me again" rather than pushing on a schedule it
                    // has to guess at.
                    "diagnostics": { "refreshSupport": true },
                    "symbol": { "dynamicRegistration": false },
                    // Renaming a Rust module renames its file, and a server told the client
                    // cannot do that refuses the whole rename rather than doing the text half.
                    "workspaceEdit": {
                        "documentChanges": true,
                        "resourceOperations": ["create", "rename", "delete"],
                    },
                },
                // Without this rust-analyzer stays silent through the minute it spends
                // fetching metadata and indexing, and the editor looks broken.
                "window": { "workDoneProgress": true },
                "textDocument": {
                    "synchronization": { "didSave": true },
                    // The panel shows the answer as it arrives rather than rendering markdown,
                    // so ask for prose instead of fences and link syntax to strip.
                    "hover": { "contentFormat": ["plaintext"] },
                    // Asking for diagnostics rather than waiting to be told.
                    "diagnostic": { "dynamicRegistration": false },
                    // Servers refuse outright rather than trying: rust-analyzer replies
                    // "Client does not support rename capability" to a rename it was never
                    // told we could take. `prepareSupport` is false because the name under the
                    // cursor is read from the buffer rather than asked for.
                    "rename": { "dynamicRegistration": false, "prepareSupport": false },
                    // Without `codeActionLiteralSupport` a server may only answer with
                    // `Command`s, which need `workspace/executeCommand` to run; the literal
                    // form is what carries its own edits. `resolveSupport` then asks for the
                    // list without those edits and fills in the one that gets chosen, which
                    // works only with `dataSupport`: the server's `data` is how it recognises
                    // the action being asked about, and is handed back untouched.
                    //
                    // `disabledSupport` is deliberately absent — it says the client can show
                    // an action it cannot take, and this one drops those.
                    "codeAction": {
                        "dynamicRegistration": false,
                        "codeActionLiteralSupport": {
                            "codeActionKind": {
                                "valueSet": [
                                    "",
                                    "quickfix",
                                    "refactor",
                                    "refactor.extract",
                                    "refactor.inline",
                                    "refactor.rewrite",
                                    "source",
                                    "source.organizeImports",
                                ],
                            },
                        },
                        "dataSupport": true,
                        "resolveSupport": { "properties": ["edit"] },
                    },
                    // The tree rather than the flat list: it says which item is inside which.
                    // A server may only have the flat one, which is why both shapes are read.
                    "documentSymbol": {
                        "dynamicRegistration": false,
                        "hierarchicalDocumentSymbolSupport": true,
                    },
                    "definition": { "dynamicRegistration": false },
                    "references": { "dynamicRegistration": false },
                    "formatting": { "dynamicRegistration": false },
                },
                // rust-analyzer's own "done loading, ask me anything". Nothing in the standard
                // protocol tells a server that answered `initialize` from one that can analyse.
                "experimental": { "serverStatusNotification": true },
            },
            "clientInfo": { "name": "keydo" },
        });
        // Absent rather than null when the user configured nothing: a server reading the key
        // should find nothing there, not an empty answer.
        if let Some(options) = &self.initialization_options {
            params["initializationOptions"] = options.clone();
        }
        Message::request(INITIALIZE_ID, "initialize", params)
    }
}

fn did_open(uri: &str, document: &OpenDocument) -> Message {
    Notice::DidOpen {
        uri: uri.to_string(),
        language_id: document.language_id.clone(),
        version: document.version,
        text: document.text.clone(),
    }
    .into_message()
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::sync::Mutex;

    use keydo_core::dispatch::Audience;
    use keydo_core::dispatch::DispatchBus;
    use keydo_core::dispatch::DispatchMessage;
    use keydo_core::dispatch::DispatchSink;
    use keydo_core::event::Event;

    use super::*;

    /// Collects dispatched events so a test can assert on what reached the main loop.
    #[derive(Default)]
    struct Collector {
        events: Mutex<Vec<Event>>,
    }

    impl DispatchSink for Collector {
        fn dispatch(&self, _audience: Audience, message: DispatchMessage) {
            if let DispatchMessage::Event(event) = message {
                self.events.lock().expect("not poisoned").push(event);
            }
        }
    }

    impl Collector {
        /// Reads the first event carrying a `T`. Every session shares one collector with the
        /// events it dispatches for its own lifecycle, so a test picks out the one it is after.
        fn find<T: 'static, R>(&self, read: impl Fn(&T) -> R) -> Option<R> {
            self.events
                .lock()
                .expect("not poisoned")
                .iter()
                .find_map(|event| event.payload.downcast_ref::<T>().map(&read))
        }
    }

    /// A session wired to channels instead of a process, plus the two ends a fake server
    /// needs: what the session sends, and what the session is told.
    struct Harness {
        outbound: mpsc::UnboundedSender<Outbound>,
        to_session: mpsc::UnboundedSender<Message>,
        from_session: mpsc::UnboundedReceiver<Message>,
        events: Arc<Collector>,
        key: ServerKey,
    }

    fn bus() -> DispatchBus {
        DispatchBus::new(Arc::new(Collector::default()))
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

    /// A session started with server settings, the way a `[language-server.x.config]` table
    /// reaches one.
    fn harness_configured(name: &str, root: &str, options: Option<Value>) -> Harness {
        let (session, harness) = session_for(name, root, options);
        tokio::spawn(session.run());
        harness
    }

    /// A session and the ends a fake server holds, with nothing driving it. A test stepping
    /// through message by message calls into the session directly, rather than racing the two
    /// channels a spawned `run` reads in whichever order they arrive.
    fn session_for(name: &str, root: &str, options: Option<Value>) -> (Session, Harness) {
        let (outgoing, from_session) = mpsc::unbounded_channel();
        let (to_session, incoming) = mpsc::unbounded_channel();
        let (notices_tx, notices) = mpsc::unbounded_channel();
        // Each session gets its own bus, so a test reads only its own events.
        let events = Arc::new(Collector::default());
        let dispatch = DispatchBus::new(events.clone());

        let key = ServerKey { name: name.to_string(), root: PathBuf::from(root) };
        let connection = transport::Transport { outgoing, incoming };
        let session =
            Session::new(key.clone(), SessionId(1), connection, notices, dispatch, options);
        (session, Harness { outbound: notices_tx, to_session, from_session, events, key })
    }

    /// Waits for the session to reach `predicate`, so a test never races the task.
    async fn await_state(key: &ServerKey, predicate: impl Fn(&State) -> bool) -> State {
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

    /// A server refuses what the client never claimed, so every feature the plugin implements
    /// has to be declared. Missing one fails at the moment the user presses the key, with an
    /// error about the client rather than about their code.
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
        ] {
            assert!(
                text_document[feature].is_object(),
                "{feature} is implemented but not declared: {text_document}"
            );
        }
        assert!(
            params["capabilities"]["workspace"]["symbol"].is_object(),
            "searching the project for a symbol is a workspace capability, not a document one"
        );
        assert_eq!(
            params["capabilities"]["workspace"]["workspaceEdit"]["documentChanges"], true,
            "a rename answers with an edit across files"
        );
        let operations =
            &params["capabilities"]["workspace"]["workspaceEdit"]["resourceOperations"];
        for operation in ["create", "rename", "delete"] {
            assert!(
                operations
                    .as_array()
                    .is_some_and(|claimed| claimed.iter().any(|value| value == operation)),
                "{operation} is implemented but not declared: {operations}"
            );
        }
    }

    /// Settings have to reach the server in the handshake: several of them decide what it does
    /// while it loads, which is over before anything else could carry them.
    #[tokio::test]
    async fn a_servers_settings_ride_along_with_the_handshake() {
        let options = json!({ "diagnostics": { "experimental": { "enable": true } } });
        let mut harness = harness_configured("rust-analyzer", "/w", Some(options.clone()));

        let Message::Request { params, .. } = next(&mut harness).await else {
            panic!("initialize is a request");
        };

        assert_eq!(params["initializationOptions"], options);
    }

    #[tokio::test]
    async fn a_server_with_no_settings_is_sent_no_options_at_all() {
        let mut harness = harness();

        let Message::Request { params, .. } = next(&mut harness).await else {
            panic!("initialize is a request");
        };

        assert!(
            params.get("initializationOptions").is_none(),
            "an absent key, not a null: {params}"
        );
    }

    /// The editor does not wait on a server, so a document can be opened and typed into before
    /// one has finished starting. Replaying every notice would hold a copy of the document per
    /// keystroke for a server that may never answer.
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
        }));
        assert!(harness.from_session.try_recv().is_err(), "nothing precedes the handshake");

        let _ = session.handle(ok_response(INITIALIZE_ID));

        let Some(Message::Notification { method, .. }) = harness.from_session.recv().await else {
            panic!("initialized is a notification");
        };
        assert_eq!(method, "initialized", "nothing may precede the initialized notification");

        let Some(Message::Notification { method, params }) = harness.from_session.recv().await
        else {
            panic!("didOpen is a notification");
        };
        assert_eq!(method, "textDocument/didOpen");
        assert_eq!(params["textDocument"]["version"], 2, "the text it ended up holding");
        assert_eq!(params["textDocument"]["text"], "fn ab() {}");
        assert!(harness.from_session.try_recv().is_err(), "announced once, and that is all");
    }

    /// A document closed before the handshake came back is not open, and announcing it would
    /// leave the server holding a buffer the editor does not have.
    #[tokio::test]
    async fn a_document_closed_before_the_handshake_is_never_announced() {
        let (mut session, mut harness) = session_for("closed-early-test", "/closed-early", None);

        session.send(Outbound::Notice(Notice::DidOpen {
            uri: "file:///closed-early/a.rs".into(),
            language_id: "rust".into(),
            version: 1,
            text: "fn a() {}".into(),
        }));
        session
            .send(Outbound::Notice(Notice::DidClose { uri: "file:///closed-early/a.rs".into() }));

        let _ = session.handle(ok_response(INITIALIZE_ID));

        let Some(Message::Notification { method, .. }) = harness.from_session.recv().await else {
            panic!("initialized is a notification");
        };
        assert_eq!(method, "initialized");
        assert!(harness.from_session.try_recv().is_err(), "nothing was announced");
    }

    #[tokio::test]
    async fn a_notice_after_the_handshake_goes_straight_out() {
        let mut harness = harness();
        let _initialize = next(&mut harness).await;
        harness.to_session.send(ok_response(INITIALIZE_ID)).expect("session alive");
        let _initialized = next(&mut harness).await;

        harness
            .outbound
            .send(Outbound::Notice(Notice::DidSave { uri: "file:///work/a.rs".into() }))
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

        // Nothing comes back over the wire, so poll the collector instead.
        let published = tokio::time::timeout(std::time::Duration::from_secs(5), async {
            loop {
                let found = harness.events.find(|published: &PublishedDiagnostics| {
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
        assert_eq!(published.3, "cannot find value `a`");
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
            config: None,
            roots: Vec::new(),
        };
        let key = ServerKey { name: "missing".into(), root: PathBuf::from(".") };
        let result = servers.ensure_started(&key, &config, &bus());
        assert!(matches!(result, Err(StartError::Spawn { .. })));
        assert!(servers.is_empty(), "a server that failed to spawn is not recorded as running");
    }

    #[tokio::test]
    async fn a_second_buffer_reuses_the_running_server() {
        // `cat` never answers initialize, which is fine: this is about the start bookkeeping.
        let mut servers = Servers::default();
        let config = ServerConfig {
            command: "cat".into(),
            args: Vec::new(),
            config: None,
            roots: Vec::new(),
        };
        let key = ServerKey { name: "cat".into(), root: PathBuf::from(".") };

        assert!(servers.ensure_started(&key, &config, &bus()).expect("first start"));
        assert!(!servers.ensure_started(&key, &config, &bus()).expect("second start"));
        assert_eq!(servers.len(), 1);
        assert!(servers.is_running(&key));
    }

    /// Answering `initialize` means reachable, not ready: rust-analyzer answers it in a tenth
    /// of a second and then spends a minute becoming able to say anything useful.
    #[tokio::test]
    async fn the_handshake_leaves_the_server_loading() {
        let mut harness = harness_named("ready-test", "/ready");
        let _initialize = next(&mut harness).await;
        harness.to_session.send(ok_response(INITIALIZE_ID)).expect("session alive");

        let state = await_state(&harness.key, |state| *state != State::Starting).await;
        assert_eq!(state, State::Loading { activity: None });
    }

    /// The server's own quiescence signal is what readiness means, and reaching it hands the
    /// open documents back so anything edited while it was loading finally gets diagnosed.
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

    /// Saving makes rust-analyzer run a check, a `$/progress` stream of its own. That stream
    /// ending is not the server becoming un-ready, and no further `serverStatus` is coming to
    /// say so — quiescence never changed.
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
                method,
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

    /// "Ask me again" has to be answered or the server blocks, and has to reach the editor or
    /// nothing does the asking.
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

        let told = harness.events.find(|_: &StaleDiagnostics| ()).is_some();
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
            .find(|learned: &LearnedCapabilities| {
                (learned.server.clone(), learned.capabilities.clone())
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

    /// Closing the last buffer in the second before a server answers `initialize` is still a
    /// wind-down the user asked for. Holding it until the handshake ends the session as a
    /// surprise instead, and they are shown an error about it.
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
        drop(harness);

        let Err(RequestFailed::Disconnected { method }) = settled(&landed).await else {
            panic!("expected a disconnect");
        };
        assert_eq!(method, "textDocument/hover");
    }

    /// gopls sets up the workspace while it loads packages. Folding the two into one state
    /// makes the first `end` look like the end of loading, and the panel vanishes with work
    /// still running.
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
            progress("a", json!({ "kind": "end" })),
            // Answered in order on the same channel, so its response means every progress
            // notification before it has been folded in — no polling, no race.
            Message::request(31, "window/workDoneProgress/create", json!({})),
        ] {
            harness.to_session.send(message).expect("session alive");
        }
        let _granted = next(&mut harness).await;

        assert_eq!(
            status().state_of(&harness.key),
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
                result: Err(crate::jsonrpc::ResponseError {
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
                result: Err(crate::jsonrpc::ResponseError {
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
        drop(harness);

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

    /// A server that never reports status still has to reach ready, or the indicator would
    /// spin forever for everything that is not rust-analyzer.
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
        await_state(&harness.key, |state| *state == State::Loading { activity: None }).await;

        let progress = |value: serde_json::Value| {
            Message::notification("$/progress", json!({ "token": "t", "value": value }))
        };

        harness
            .to_session
            .send(progress(json!({ "kind": "begin", "title": "Indexing", "percentage": 0 })))
            .expect("session alive");
        let state = await_state(&harness.key, |state| {
            matches!(state, State::Loading { activity: Some(_) })
        })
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
