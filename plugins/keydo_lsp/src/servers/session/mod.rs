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
mod tests;
