//! One server connection for its lifetime.

use std::collections::HashMap;
use std::ops::ControlFlow;
use std::time::Duration;

use gen_lsp_types::ApplyWorkspaceEditRequest;
use gen_lsp_types::ApplyWorkspaceEditResult;
use gen_lsp_types::CancelNotification;
use gen_lsp_types::CancelParams;
use gen_lsp_types::ConfigurationRequest;
use gen_lsp_types::DiagnosticRefreshRequest;
use gen_lsp_types::DidChangeConfigurationNotification;
use gen_lsp_types::DidChangeConfigurationParams;
use gen_lsp_types::DidChangeWatchedFilesRegistrationOptions;
use gen_lsp_types::ExitNotification;
use gen_lsp_types::Id;
use gen_lsp_types::InitializeRequest;
use gen_lsp_types::InitializedNotification;
use gen_lsp_types::InitializedParams;
use gen_lsp_types::InlayHintRefreshRequest;
use gen_lsp_types::LspNotificationMethod;
use gen_lsp_types::LspRequestMethod;
use gen_lsp_types::ProgressParams;
use gen_lsp_types::ProgressToken;
use gen_lsp_types::PublishDiagnosticsParams;
use gen_lsp_types::RegistrationParams;
use gen_lsp_types::RegistrationRequest;
use gen_lsp_types::Request;
use gen_lsp_types::SemanticTokensRefreshRequest;
use gen_lsp_types::ShutdownRequest;
use gen_lsp_types::UnregistrationParams;
use gen_lsp_types::UnregistrationRequest;
use gen_lsp_types::WorkDoneProgressCreateRequest;
use keydo_core::dispatch::DispatchBus;
use keydo_core::notification::Notification;
use keydo_core::notification::UserNotification;
use keydo_core::watch::FileWatcher;
use ropey::Rope;
use serde::Deserialize;
use serde_json::Value;
use tokio::sync::mpsc;

use crate::apply::EditRequested;
use crate::apply::ResolvedEdit;
use crate::config;
use crate::config::ServerConfig;
use crate::diagnostic::DiagnosticsPublished;
use crate::diagnostic::DiagnosticsStale;
use crate::diagnostic::PublishedDiagnostics;
use crate::diagnostic::StaleDiagnostics;
use crate::extension::Notified;
use crate::extension::ServerNotified;
use crate::inlay::HintsStale;
use crate::inlay::StaleHints;
use crate::semantic::StaleTokens;
use crate::semantic::TokensStale;
use crate::servers::CapabilitiesLearned;
use crate::servers::EditReply;
use crate::servers::LearnedCapabilities;
use crate::servers::Method;
use crate::servers::Notice;
use crate::servers::OnAnswer;
use crate::servers::Outbound;
use crate::servers::RequestFailed;
use crate::servers::status::Activity;
use crate::servers::status::ServerKey;
use crate::servers::status::ServerStatusChanged;
use crate::servers::status::SessionId;
use crate::servers::status::State;
use crate::servers::status::server_states;
use crate::servers::watched;
use crate::servers::watched::Rescans;
use crate::servers::watched::Watched;
use crate::wire::capabilities;
use crate::wire::capabilities::Capabilities;
use crate::wire::capabilities::Sync;
use crate::wire::capabilities::TokenNames;
use crate::wire::decode;
use crate::wire::jsonrpc::INVALID_PARAMS;
use crate::wire::jsonrpc::METHOD_NOT_FOUND;
use crate::wire::jsonrpc::Message;
use crate::wire::jsonrpc::RequestId;
use crate::wire::jsonrpc::ResponseError;
use crate::wire::progress;
use crate::wire::progress::WorkDone;
use crate::wire::transport;
use crate::wire::uri;
use crate::wire::workspace::WorkspaceEdit;

/// Sleeps until `deadline`, or forever when there is none.
async fn wait_until(deadline: Option<tokio::time::Instant>) {
    match deadline {
        Some(at) => tokio::time::sleep_until(at).await,
        None => std::future::pending().await,
    }
}

/// Owns one server connection for its lifetime.
pub(crate) struct Session {
    pub(crate) key: ServerKey,
    /// Which run of this server this is.
    session: SessionId,
    outgoing: mpsc::UnboundedSender<Message>,
    incoming: mpsc::UnboundedReceiver<Message>,
    outgoing_queue: mpsc::UnboundedReceiver<Outbound>,
    /// Gets results to the editor.
    pub(crate) dispatch: DispatchBus,
    handshaken: bool,
    /// Requests that arrived before the handshake.
    queued: Vec<Outbound>,
    /// Requests sent and not yet answered, by id. Each reply runs exactly once.
    pending: HashMap<RequestId, (Method, OnAnswer)>,
    /// What the server said it can do, read from the handshake.
    capabilities: Capabilities,
    /// A `shutdown` has gone out, so the answer to it means "now send `exit`".
    shutting_down: bool,
    /// Why this session gave up on the server, when it was the one to.
    gave_up: Option<String>,
    /// When to stop waiting for that answer.
    wind_down_by: Option<tokio::time::Instant>,
    /// How long the server gets to answer `initialize`. Until it does, every request for it waits
    /// and the loading panel stays up.
    startup_timeout: Duration,
    /// When to stop waiting for the answer to `initialize`; cleared once it arrives.
    handshake_by: Option<tokio::time::Instant>,
    /// This server sends `experimental/serverStatus`, which says when loading is over.
    reports_status: bool,
    /// The server has said every queued task is done. Only `experimental/serverStatus` sets it.
    quiescent: bool,
    /// The `$/progress` streams in flight, oldest first, under the token the server gave each.
    progress: Vec<(ProgressToken, Activity)>,
    /// What each open document currently holds, as last sent.
    documents: HashMap<String, OpenDocument>,
    /// The server's own settings, sent around the handshake and whenever it asks for them.
    settings: Option<Value>,
    /// The semantic token types and modifiers the server is told this client reads.
    token_names: TokenNames,
    watcher: FileWatcher,
    /// Looks at watched files again; started with the first watch.
    rescans: Option<Rescans>,
    /// The files watched for the server, by the id it registered them under.
    watched: HashMap<String, Vec<Watched>>,
}

/// One document the server has been told about.
#[derive(Clone)]
struct OpenDocument {
    language_id: String,
    version: i32,
    /// What the server was last told this holds, kept so it can be told again. A rope, so an
    /// incremental change updates it without building a string per keystroke.
    text: Rope,
}

const INITIALIZE_ID: i64 = 1;
pub(crate) const SHUTDOWN_ID: i64 = 2;

/// rust-analyzer's own notification that says when loading is over.
const SERVER_STATUS: &str = "experimental/serverStatus";

/// How long a server asked to wind down gets to exit before it is killed.
pub(crate) const WIND_DOWN: Duration = Duration::from_secs(2);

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
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Ended {
    AsAsked,
    /// The server went while it was still wanted, and why, when that is known.
    Lost(Option<String>),
}

impl Ended {
    /// The one thing the user is told about the ending, if anything.
    pub(crate) fn notification(&self, server: &str) -> Option<Notification> {
        match self {
            Self::AsAsked => None,
            Self::Lost(None) => Some(Notification::error(format!("{server} disconnected"))),
            Self::Lost(Some(reason)) => {
                Some(Notification::error(format!("{server} disconnected: {reason}")))
            }
        }
    }
}

impl Session {
    pub(crate) fn new(
        key: ServerKey,
        session: SessionId,
        connection: transport::Transport,
        outgoing_queue: mpsc::UnboundedReceiver<Outbound>,
        dispatch: DispatchBus,
        watcher: FileWatcher,
        config: &ServerConfig,
    ) -> Self {
        Self {
            key,
            session,
            outgoing: connection.outgoing,
            incoming: connection.incoming,
            outgoing_queue,
            dispatch,
            settings: config.settings(),
            token_names: config.semantic_tokens.names(),
            handshaken: false,
            queued: Vec::new(),
            pending: HashMap::new(),
            capabilities: Capabilities::default(),
            shutting_down: false,
            gave_up: None,
            wind_down_by: None,
            startup_timeout: config.startup_timeout,
            handshake_by: None,
            reports_status: false,
            quiescent: false,
            progress: Vec::new(),
            documents: HashMap::new(),
            watcher,
            rescans: None,
            watched: HashMap::new(),
        }
    }

    pub(crate) async fn run(mut self) -> Ended {
        let request = Message::ask::<InitializeRequest>(
            INITIALIZE_ID,
            capabilities::client(&self.key.root, self.settings.clone(), self.token_names.clone()),
        );
        if self.outgoing.send(request).is_err() {
            tracing::error!(server = %self.key.name, "connection closed before initialize was sent");
            return Ended::Lost(None);
        }
        // Too long to count is no deadline.
        self.handshake_by = tokio::time::Instant::now().checked_add(self.startup_timeout);

        loop {
            let deadline = self.wind_down_by.or(self.handshake_by);
            let next = tokio::select! {
                message = self.incoming.recv() => message.map(Event::Received),
                // After `shutdown` the closed queue is expected.
                outbound = self.outgoing_queue.recv(), if !self.shutting_down => {
                    // Nobody is left to ask anything, so wind down as if told to.
                    Some(Event::ToSend(outbound.unwrap_or(Outbound::Shutdown)))
                }
                () = wait_until(deadline) => {
                    if self.shutting_down {
                        tracing::warn!(server = %self.key.name, "no answer to shutdown; giving up");
                    } else {
                        let reason =
                            format!("no answer to initialize in {:?}", self.startup_timeout);
                        tracing::error!(server = %self.key.name, "{reason}; giving up");
                        self.gave_up = Some(reason);
                    }
                    None
                }
            };
            // `None` means the server's end is gone: the connection is done.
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
        if self.shutting_down { Ended::AsAsked } else { Ended::Lost(self.gave_up.take()) }
    }

    /// Sends something, or holds it until the handshake comes back.
    fn send(&mut self, outbound: Outbound) {
        match outbound {
            // Never held: a wind-down asked for before the handshake still has to go out.
            Outbound::Shutdown => self.write(Outbound::Shutdown),
            Outbound::Notice(notice) => {
                if !self.wants_documents() {
                    return;
                }
                self.remember(&notice);
                // Before the handshake `remember` is the whole of it.
                if self.handshaken && self.wants(&notice) {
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
                let message = Message::request(id, method.as_ref(), params);
                self.pending.insert(RequestId::Number(id), (method, reply));
                message
            }
            Outbound::Shutdown => {
                // The protocol asks for `shutdown`, an answer, then `exit`.
                self.shutting_down = true;
                self.wind_down_by = Some(tokio::time::Instant::now() + WIND_DOWN);
                Message::ask::<ShutdownRequest>(SHUTDOWN_ID, ())
            }
            Outbound::Cancel { id } => {
                // Stop matching the answer: the server may already have sent one.
                if let Some((_, reply)) = self.pending.remove(&RequestId::Number(id)) {
                    reply(Err(RequestFailed::Cancelled));
                }
                // `Id::Int` holds an `i32`; ids count up from a handful and never pass it.
                let Ok(id) = i32::try_from(id) else { return };
                Message::tell::<CancelNotification>(CancelParams { id: Id::Int(id) })
            }
        };
        let _ = self.outgoing.send(message);
    }

    /// Fails everything still waiting.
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
        // A request that never went out is owed the same answer.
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
    fn wants_documents(&self) -> bool {
        self.capabilities.wants_open_close
    }

    /// Whether this particular notice goes on the wire. A server can hold documents and
    /// still refuse every change; it is told what it opened and nothing more.
    fn wants(&self, notice: &Notice) -> bool {
        match notice {
            Notice::DidChange { .. } => self.capabilities.sync != Sync::None,
            Notice::DidOpen { .. } | Notice::DidClose { .. } | Notice::DidSave { .. } => true,
        }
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
            Notice::DidChange { uri, version, text, .. } => {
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

    /// Announces every document opened before the handshake, at its latest text.
    fn announce_documents(&self) {
        for (uri, document) in &self.documents {
            let _ = self.outgoing.send(did_open(uri, document));
        }
    }

    fn handle(&mut self, message: Message) -> ControlFlow<()> {
        match message {
            // Only the first answer counts: a second would re-announce every document the
            // server already holds.
            Message::Response { id, result }
                if id == RequestId::Number(INITIALIZE_ID) && !self.handshaken =>
            {
                match result {
                    Ok(result) => {
                        self.capabilities = Capabilities::from_initialize(result);
                        self.dispatch.dispatch_event::<CapabilitiesLearned>(LearnedCapabilities {
                            server: self.key.clone(),
                            capabilities: self.capabilities.clone(),
                        });
                        tracing::info!(
                            server = %self.key.name,
                            root = %self.key.root.display(),
                            "initialized"
                        );
                        // Ready until it says otherwise: a server that reports no progress
                        // (pyright, ruff) would otherwise never stop loading.
                        self.set_state(State::Ready);
                        let _ = self
                            .outgoing
                            .send(Message::tell::<InitializedNotification>(InitializedParams {}));
                        // Some servers read their settings from nowhere else.
                        if let Some(settings) = self.settings.clone() {
                            let params = DidChangeConfigurationParams { settings };
                            let message =
                                Message::tell::<DidChangeConfigurationNotification>(params);
                            let _ = self.outgoing.send(message);
                        }
                        self.handshaken = true;
                        self.handshake_by = None;
                        self.announce_documents();
                        for outbound in std::mem::take(&mut self.queued) {
                            self.write(outbound);
                        }
                    }
                    Err(error) => {
                        tracing::error!(
                            server = %self.key.name,
                            "Could not initialize: {}",
                            error.message
                        );
                        self.set_state(State::Failed(error.message.clone()));
                        self.gave_up = Some(format!("Could not initialize: {}", error.message));
                        return ControlFlow::Break(());
                    }
                }
            }
            Message::Request { id, method, params } => self.answer(id, &method, params),
            Message::Notification { method, params } => self.hear(&method, params),
            Message::Response { id, result } => {
                // An answer names the id it was asked with. A server that renames it -- a string
                // for the number we sent, say -- is answering a question nobody asked.
                if id == RequestId::Number(SHUTDOWN_ID) && self.shutting_down {
                    let _ = self.outgoing.send(Message::tell::<ExitNotification>(()));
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

    /// Answers what the server asked; an unanswered request blocks the server.
    fn answer(&mut self, id: RequestId, method: &str, mut params: Value) {
        let answer = match LspRequestMethod::from(method) {
            LspRequestMethod::WorkspaceDiagnosticRefresh => {
                // "Ask me again": what the server has may have changed unseen.
                let _ = self.outgoing.send(Message::answer::<DiagnosticRefreshRequest>(id, ()));
                self.dispatch.dispatch_event::<DiagnosticsStale>(StaleDiagnostics {
                    server: self.key.clone(),
                });
                return;
            }
            LspRequestMethod::WorkspaceInlayHintRefresh => {
                let _ = self.outgoing.send(Message::answer::<InlayHintRefreshRequest>(id, ()));
                self.dispatch.dispatch_event::<HintsStale>(StaleHints { server: self.key.clone() });
                return;
            }
            LspRequestMethod::WorkspaceSemanticTokensRefresh => {
                let _ = self.outgoing.send(Message::answer::<SemanticTokensRefreshRequest>(id, ()));
                self.dispatch
                    .dispatch_event::<TokensStale>(StaleTokens { server: self.key.clone() });
                return;
            }
            LspRequestMethod::WorkspaceApplyEdit => {
                let edit = match params.get_mut("edit").map(Value::take) {
                    Some(edit) => WorkspaceEdit::from_wire(edit).map_err(|err| err.to_string()),
                    None => Err("the request carried no edit".to_string()),
                };
                match edit {
                    // The main loop answers an edit it can read.
                    Ok(edit) => {
                        let reply = EditReply::new(id, self.outgoing.clone());
                        self.dispatch.dispatch_event::<EditRequested>(ResolvedEdit {
                            edit,
                            origin: None,
                            reply: Some(reply),
                        });
                        return;
                    }
                    Err(reason) => {
                        tracing::warn!(server = %self.key.name, "refusing an applyEdit: {reason}");
                        Message::answer::<ApplyWorkspaceEditRequest>(
                            id,
                            ApplyWorkspaceEditResult {
                                applied: false,
                                failure_reason: Some(reason),
                                failed_change: None,
                            },
                        )
                    }
                }
            }
            LspRequestMethod::ClientRegisterCapability => {
                match params_of::<RegistrationRequest>(params)
                    .map_err(|err| err.to_string())
                    .and_then(|params| self.register(params))
                {
                    Ok(()) => Message::answer::<RegistrationRequest>(id, ()),
                    Err(message) => {
                        tracing::warn!(server = %self.key.name, "registration refused: {message}");
                        Message::err(
                            id,
                            ResponseError { code: INVALID_PARAMS, message, data: None },
                        )
                    }
                }
            }
            LspRequestMethod::ClientUnregisterCapability => {
                match params_of::<UnregistrationRequest>(params) {
                    Ok(params) => {
                        self.unregister(params);
                        Message::answer::<UnregistrationRequest>(id, ())
                    }
                    Err(err) => {
                        let message = err.to_string();
                        tracing::warn!(server = %self.key.name, "unregistration refused: {message}");
                        Message::err(
                            id,
                            ResponseError { code: INVALID_PARAMS, message, data: None },
                        )
                    }
                }
            }
            LspRequestMethod::WorkspaceConfiguration => {
                match params_of::<ConfigurationRequest>(params) {
                    Ok(params) => {
                        let settings = self.settings.as_ref().unwrap_or(&Value::Null);
                        let answers = params
                            .items
                            .iter()
                            .map(|item| config::section(settings, item.section.as_deref()))
                            .collect();
                        Message::answer::<ConfigurationRequest>(id, answers)
                    }
                    Err(err) => {
                        let message = err.to_string();
                        tracing::warn!(server = %self.key.name, "configuration refused: {message}");
                        Message::err(
                            id,
                            ResponseError { code: INVALID_PARAMS, message, data: None },
                        )
                    }
                }
            }
            // Consent to the server opening a progress stream.
            LspRequestMethod::WindowWorkDoneProgressCreate => {
                Message::answer::<WorkDoneProgressCreateRequest>(id, ())
            }
            _ => {
                tracing::debug!(server = %self.key.name, "unhandled server request: {method}");
                Message::err(
                    id,
                    ResponseError {
                        code: METHOD_NOT_FOUND,
                        message: format!("{method} is not handled"),
                        data: None,
                    },
                )
            }
        };
        let _ = self.outgoing.send(answer);
    }

    /// Acts on what the server told.
    fn hear(&mut self, method: &str, params: Value) {
        match LspNotificationMethod::from(method) {
            LspNotificationMethod::TextDocumentPublishDiagnostics => {
                self.publish_diagnostics(params)
            }
            LspNotificationMethod::Progress => self.progress(params),
            LspNotificationMethod::Custom(SERVER_STATUS) => self.server_status(params),
            LspNotificationMethod::Custom(custom) => {
                self.dispatch.dispatch_event::<ServerNotified>(Notified::new(
                    self.key.name.clone(),
                    custom,
                    params,
                ))
            }
            _ => tracing::trace!(server = %self.key.name, "notification: {method}"),
        }
    }

    /// Starts what a server registered that this client acts on: watching files for it.
    fn register(&mut self, params: RegistrationParams) -> Result<(), String> {
        // Every registration is watched before any is kept, so a refused request keeps none.
        let mut registered = Vec::new();
        for registration in params.registrations {
            if registration.method != watched::METHOD {
                tracing::debug!(server = %self.key.name, "not registered: {}", registration.method);
                continue;
            }
            let options: DidChangeWatchedFilesRegistrationOptions =
                serde_json::from_value(registration.register_options.unwrap_or_default())
                    .map_err(|err| err.to_string())?;
            let rescans = self.rescans.get_or_insert_with(Rescans::start);
            let watches =
                watched::watch(&self.watcher, rescans, &self.key.root, options, &self.outgoing)?;
            registered.push((registration.id, watches));
        }
        for (id, watches) in registered {
            // Released, not stopped, so changes heard before the new watches are in place are told.
            for replaced in self.watched.insert(id, watches).into_iter().flatten() {
                replaced.release();
            }
        }
        Ok(())
    }

    fn unregister(&mut self, params: UnregistrationParams) {
        for unregistration in params.unregisterations {
            self.watched.remove(&unregistration.id);
        }
    }

    /// Hands one publish over to the main loop. Positions stay in LSP coordinates.
    fn publish_diagnostics(&self, params: Value) {
        let Some((params, diagnostics)) =
            decode::with_items::<PublishDiagnosticsParams, _>(params, "diagnostics")
        else {
            tracing::error!(server = %self.key.name, "malformed publishDiagnostics");
            return;
        };
        let Some(path) = uri::to_path(&params.uri.0) else {
            let uri = &params.uri.0;
            tracing::debug!(server = %self.key.name, "diagnostics for a non-file uri: {uri}");
            return;
        };
        self.dispatch.dispatch_event::<DiagnosticsPublished>(PublishedDiagnostics {
            server: self.key.clone(),
            path,
            diagnostics,
            version: params.version,
        });
    }

    /// Records a lifecycle change.
    fn set_state(&mut self, state: State) {
        server_states().set(self.key.clone(), self.session, state);
        self.dispatch.dispatch_event::<ServerStatusChanged>(());
    }

    /// Fold one progress report into the server's state.
    fn progress(&mut self, params: Value) {
        let params: ProgressParams = match serde_json::from_value(params) {
            Ok(params) => params,
            Err(source) => {
                tracing::debug!(server = %self.key.name, "malformed $/progress: {source}");
                return;
            }
        };
        let Some(work) = progress::work_done(&params) else {
            return;
        };
        let live = self.progress.iter().position(|(token, _)| *token == params.token);
        match work {
            WorkDone::Begin(begin) => {
                let activity = Activity { title: begin.title, percentage: begin.percentage };
                match live {
                    Some(index) => self.progress[index].1 = activity,
                    None => self.progress.push((params.token, activity)),
                }
            }
            // A report names no title; keep the one its own `begin` set.
            WorkDone::Report(report) => {
                let Some(index) = live else { return };
                self.progress[index].1.percentage = report.percentage;
            }
            WorkDone::End => {
                let Some(index) = live else { return };
                self.progress.remove(index);
            }
        }
        // A server that reported an error stays failed until it says otherwise.
        if matches!(server_states().state_of(&self.key), Some(State::Failed(_))) {
            return;
        }
        let state = match self.current_activity() {
            Some(activity) => State::Loading { activity: Some(activity) },
            // A status-reporting server is ready only once it has said it is quiescent.
            None if self.reports_status && !self.quiescent => State::Loading { activity: None },
            None => State::Ready,
        };
        // Each dispatch costs a full redraw, so only spend one on a real change.
        if server_states().state_of(&self.key).as_ref() == Some(&state) {
            return;
        }
        self.set_state(state);
    }

    /// Fold rust-analyzer's own readiness signal into the server's state.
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

        let message = status_report.message;
        let state = match (status_report.health.as_str(), status_report.quiescent) {
            ("error", _) => State::Failed(
                message.clone().unwrap_or_else(|| "The server reported an error".to_string()),
            ),
            (_, true) => State::Ready,
            (_, false) => State::Loading { activity: self.current_activity() },
        };
        if server_states().state_of(&self.key).as_ref() == Some(&state) {
            return;
        }
        let became_ready = state == State::Ready;
        if let State::Failed(_) = &state {
            let server = &self.key.name;
            let notice = match &message {
                Some(message) => format!("{server} reports: {message}"),
                None => format!("{server} reports an error"),
            };
            self.dispatch.dispatch_event::<UserNotification>(Notification::error(notice));
        }
        self.set_state(state);
        // A pull server gets asked; a push-only one gets the documents handed back.
        if became_ready && !self.capabilities.pull_diagnostics {
            self.reannounce_documents();
        }
    }

    fn current_activity(&self) -> Option<Activity> {
        self.progress.last().map(|(_, activity)| activity.clone())
    }
}

/// What a server sent with `R`, read as the protocol spells it.
fn params_of<R: Request>(params: Value) -> Result<R::Params, serde_json::Error> {
    serde_json::from_value(params)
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
        fn find<E: keydo_core::event::Event, R>(
            &self,
            read: impl Fn(&E::Payload) -> R,
        ) -> Option<R> {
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
        let harness =
            Harness { outbound: notices_tx, to_session, from_session, events, key, watcher };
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

        assert!(
            params.get("initializationOptions").is_none(),
            "an absent key, not a null: {params}"
        );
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

        let Some(Message::Notification { method, params }) = harness.from_session.recv().await
        else {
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
    async fn a_notification_outside_the_protocol_is_passed_on_for_other_plugins() {
        let harness = handshaken("notified", "/notified").await;
        let params =
            json!({ "textDocument": { "uri": "file:///notified/a.lean" }, "processing": [] });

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

        let seen = tokio::time::timeout(
            std::time::Duration::from_millis(250),
            harness.from_session.recv(),
        )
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

        let seen = tokio::time::timeout(
            std::time::Duration::from_millis(250),
            harness.from_session.recv(),
        )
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
        let asked =
            [ask(&harness, 31, "textDocument/hover"), ask(&harness, 32, "textDocument/hover")];
        let _sent = (next(&mut harness).await, next(&mut harness).await);

        drop(harness.to_session);

        assert_eq!(
            told(&harness.events, &harness.key.name, running).await,
            ["gone-test disconnected"]
        );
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

        let params =
            json!({ "unregisterations": [{ "id": "dropped", "method": watched::METHOD }] });
        let request = Message::request(41, "client/unregisterCapability", params);
        harness.to_session.send(request).expect("session alive");
        assert_eq!(
            answer_to(&mut harness, 41).await,
            Message::ok(RequestId::Number(41), Value::Null)
        );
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
}
