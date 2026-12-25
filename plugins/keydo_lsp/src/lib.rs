//! Language server support: diagnostics, hover, goto definition, find references, code
//! actions, rename, formatting, and symbol search over a file or the project.

mod apply;
pub mod code_action;
pub mod completion;
pub mod config;
mod diagnostic;
pub mod extension;
mod format;
pub mod goto;
pub mod hover;
mod inlay;
pub mod references;
pub mod rename;
mod semantic;
mod servers;
pub mod settings;
mod settle;
pub mod signature;
pub mod symbol;
mod ui;
mod wire;

use std::collections::HashMap;
use std::collections::HashSet;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::PoisonError;
use std::sync::atomic::AtomicBool;

pub use diagnostic::nav::GotoFirstDiagnostic;
pub use diagnostic::nav::GotoLastDiagnostic;
pub use diagnostic::nav::GotoNextDiagnostic;
pub use diagnostic::nav::GotoPrevDiagnostic;
use gen_lsp_types::Position;
use gen_lsp_types::Range;
use gen_lsp_types::SignatureHelpParams;
use gen_lsp_types::SignatureHelpRequest;
use gen_lsp_types::TextDocumentContentChangePartial;
use gen_lsp_types::TextDocumentIdentifier;
use gen_lsp_types::TextDocumentPositionParams;
use gen_lsp_types::Uri;
use gen_lsp_types::WorkDoneProgressParams;
use keydo_core::buffer::core::BufferSource;
use keydo_core::buffer::core::FileLoad;
use keydo_core::buffer::events::BufferClosed;
use keydo_core::buffer::events::BufferEdit;
use keydo_core::buffer::events::BufferEdited;
use keydo_core::buffer::events::BufferOpened;
use keydo_core::buffer::events::BufferRetargeted;
use keydo_core::buffer::events::BufferSaved;
use keydo_core::buffer::events::Retarget;
use keydo_core::buffer::events::SavedFile;
use keydo_core::buffer::store::BufferReads;
use keydo_core::buffer::store::canonical;
use keydo_core::context::Ctx;
use keydo_core::context::CtxMut;
use keydo_core::context::Global;
use keydo_core::context::InWindow;
use keydo_core::dispatch::DispatchBus;
use keydo_core::mode::ModeId;
use keydo_core::notification::Notification;
use keydo_core::notification::UserNotification;
use keydo_core::plugin::Plugin;
use keydo_core::plugin::registrar::PluginRegistrar;
use keydo_core::tui::widget::editor::Editor;
use keydo_core::tui::widget::editor::events::SelectionChanged;
use keydo_core::window::WindowClosed;
use keydo_core::window::WindowOpened;
use keydo_core::window::handle::Handle;
use keydo_core_actions::CoreActionsPlugin;
use keydo_stdx::error::with_causes;
use keydo_types::BufferId;
use keydo_types::WindowId;
use ropey::Rope;
use serde_json::Value;

use crate::code_action::CodeActionsResolved;
use crate::code_action::ParkedActions;
use crate::completion::CompletionDocsResolved;
use crate::completion::CompletionDocsWanted;
use crate::completion::CompletionImportsResolved;
use crate::completion::CompletionResolved;
use crate::config::ServerConfig;
use crate::diagnostic::Counts;
use crate::diagnostic::DiagnosticsPublished;
use crate::diagnostic::DiagnosticsReported;
use crate::diagnostic::DiagnosticsStale;
use crate::diagnostic::decoration::DiagnosticDecorationProvider;
use crate::diagnostic::decoration::DiagnosticGutter;
use crate::diagnostic::decoration::DiagnosticLineLayout;
use crate::extension::ServerStarted;
use crate::extension::ServerStopped;
use crate::extension::Started;
use crate::extension::Stopped;
use crate::goto::GotoResolved;
use crate::goto::ParkedLocations;
use crate::hover::HoverResolved;
use crate::inlay::HintsResolved;
use crate::inlay::HintsStale;
use crate::references::ReferencesResolved;
use crate::rename::RenameResolved;
use crate::semantic::TokenDecoration;
use crate::semantic::TokensResolved;
use crate::semantic::TokensStale;
use crate::servers::CapabilitiesLearned;
use crate::servers::LearnedCapabilities;
use crate::servers::Notice;
use crate::servers::OnAnswer;
use crate::servers::RequestFailed;
use crate::servers::Servers;
use crate::servers::StartError;
use crate::servers::status;
use crate::servers::status::ServerKey;
use crate::servers::status::ServerStatusChanged;
use crate::signature::ResolvedSignature;
use crate::signature::SignatureResolved;
use crate::signature::panel::SignaturePanel;
use crate::symbol::DocumentSymbolsResolved;
use crate::ui::loading;
use crate::ui::loading::LoadingWidget;
use crate::ui::panel;
use crate::ui::picker::Parked;
use crate::wire::capabilities::Capabilities;
use crate::wire::capabilities::Feature;
use crate::wire::capabilities::FeatureRequest;
use crate::wire::capabilities::Sync;
use crate::wire::document_version;
use crate::wire::position;
use crate::wire::sync;
use crate::wire::uri;

/// A buffer the servers have been told about.
struct TrackedBuffer {
    uri: String,
    /// The same file as `uri`, decoded.
    path: PathBuf,
    /// What servers call its language, which need not be the language's name.
    language_id: String,
    servers: Vec<ServerKey>,
}

impl TrackedBuffer {
    /// The document, as a request names it.
    fn document(&self) -> TextDocumentIdentifier {
        TextDocumentIdentifier { uri: Uri(self.uri.clone()) }
    }

    /// `position` in the document, as a request names it.
    fn at(&self, position: Position) -> TextDocumentPositionParams {
        TextDocumentPositionParams { text_document: self.document(), position }
    }
}

/// Where the primary selection is, in the shapes the requests want.
struct Selected {
    /// The cursor as a char offset.
    offset: usize,
    /// The cursor in LSP coordinates: 0-based line, column in UTF-16 code units.
    position: Position,
    /// The whole selection.
    range: Range,
}

/// A document as the servers were last told it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Held {
    text: Rope,
    version: i32,
}

/// What one feature does with one server's answer.
type OnResult = Box<dyn FnOnce(Value) + Send>;

struct DocumentRequest<Id> {
    buffer_id: BufferId,
    id: Id,
}

#[derive(Default)]
pub struct LspPlugin {
    servers: Servers,
    tracked: HashMap<BufferId, TrackedBuffer>,
    diagnostics: diagnostic::Tracker,
    /// Times the moment the editing stops.
    settling: settle::Settling,
    /// What the servers were last told each file holds, which is what an edit is described
    /// against: by the time the event arrives the buffer already holds the edit.
    ///
    /// By file rather than by buffer: a server has one document per URI however many buffers
    /// show it.
    sent: HashMap<PathBuf, Held>,
    /// A code action's command, held until the edit before it has reached the server.
    pending_command: Option<code_action::PendingCommand>,
    /// Buffers whose inlay hints are out of date. A whole file's worth of answer, so they are
    /// asked for when the editing stops rather than per keystroke.
    stale_hints: HashSet<BufferId>,
    /// Each window's latest request id per server and feature, cancelled by that window's next
    /// ask of the feature. Signature help and completion take theirs when answered; gathered
    /// features leave theirs until then.
    in_flight: HashMap<(ServerKey, Feature, WindowId), DocumentRequest<i64>>,
    /// The same for inlay hints, keyed by buffer: two files can be waiting on one server.
    in_flight_hints: HashMap<(ServerKey, BufferId), i64>,
    /// Where every buffer's semantic tokens stand.
    tokens: semantic::State,
    /// The same for pulled diagnostics, keyed by buffer. Left in place when the buffer closes:
    /// the answer is still stored for the path, and folding it clears the entry.
    in_flight_diagnostics: HashMap<(ServerKey, BufferId), i64>,
    /// Each window's latest question per server and channel, asked for another plugin.
    in_flight_asks: HashMap<(ServerKey, WindowId, String), DocumentRequest<i64>>,
    /// Each window's question for the documentation of the item its completion list chose.
    in_flight_documentation: HashMap<WindowId, (ServerKey, i64)>,
    /// Per buffer, the latest version each author's edits produced; `None` is an edit no window
    /// made. Tells a window's own typing apart from anyone else's edits.
    edited_by: HashMap<BufferId, HashMap<Option<WindowId>, u64>>,
    /// The same for project searches, keyed by the search too: two can be open at once.
    in_flight_workspace_symbols: HashMap<(u64, ServerKey), i64>,
    /// Each window's latest question asked of every server, per feature; only its answers are
    /// acted on.
    gathers: HashMap<(Feature, WindowId), DocumentRequest<u64>>,
    /// Numbers the next question asked of every server.
    next_gather: u64,
    references: Parked<ParkedLocations>,
    /// The offers must still be here when a row is chosen.
    code_actions: Parked<ParkedActions>,
    document_symbols: Parked<Vec<symbol::Symbol>>,
    /// Where the open project searches put their results.
    workspace_symbol_results: symbol::Results,
    /// Numbers the next project search.
    next_search: u64,
    /// Each open window's panel for the signature of the call being typed into.
    signature_panels: HashMap<WindowId, Handle<SignaturePanel>>,
    /// Windows currently showing a signature, and the server that answered. An open panel
    /// keeps asking it as the arguments are typed, which moves the highlight along and closes
    /// it at the end of a call.
    showing_signature: HashMap<WindowId, ServerKey>,
    /// Where each window last asked for a signature: the buffer, its version and the cursor.
    signature_asked_at: HashMap<WindowId, (BufferId, u64, usize)>,
    /// What each running server said it can do.
    capabilities: HashMap<ServerKey, Capabilities>,
    /// The servers each open buffer would have if any of them were installed.
    not_installed: HashMap<BufferId, Vec<String>>,
    /// Servers already reported as unable to start, so each is said once.
    reported_start_failures: HashSet<ServerKey>,
    /// The servers ready as of the last status change, so each change into ready is noticed once.
    ready: HashSet<ServerKey>,
    /// Whether the loading animation is already running; one ticker drives every window.
    ticking: Arc<AtomicBool>,
}

/// Every server's answer to one question.
pub(crate) struct Gathered<T> {
    /// Which question this answers, for [`LspPlugin::take_gathered`].
    pub id: u64,
    /// In the file's configured server order.
    pub answers: Vec<(ServerKey, T)>,
    pub failures: Vec<(ServerKey, RequestFailed)>,
    /// An attached server that was not asked because it has not finished starting.
    pub starting: Option<ServerKey>,
}

impl<T> Gathered<T> {
    /// What to tell the user when no server had anything to show; `None` says nothing.
    pub(crate) fn why_empty(&self, nothing_found: &str) -> Option<Notification> {
        if self.starting.is_none() && self.failures.is_empty() {
            return Some(Notification::error(nothing_found));
        }
        self.why_unanswered()
    }

    /// What kept a server from answering: one still starting, or a failure worth telling. `None`
    /// when every server asked answered, or its failure says nothing.
    pub(crate) fn why_unanswered(&self) -> Option<Notification> {
        if let Some(starting) = &self.starting {
            return Some(Notification::error(format!("{} is still starting", starting.name)));
        }
        self.failures
            .iter()
            .find_map(|(server, failure)| LspPlugin::failure_notice(&server.name, failure))
    }

    pub(crate) fn log_failures(&self) {
        for (server, failure) in &self.failures {
            tracing::warn!(server = %server.name, "{failure}");
        }
    }
}

/// A gather's replies so far, shared by every server's reply.
struct Pending<T, D> {
    id: u64,
    starting: Option<ServerKey>,
    /// One per server asked, in configured order.
    replies: Vec<(ServerKey, Option<Result<T, RequestFailed>>)>,
    /// Servers still to reply.
    left: usize,
    /// Taken by the last reply.
    done: Option<D>,
}

impl<T, D: FnOnce(Gathered<T>)> Pending<T, D> {
    /// Records the reply of the server asked `index`th, and hands everything over if it was the
    /// last.
    fn record(pending: &Mutex<Self>, index: usize, reply: Result<T, RequestFailed>) {
        let (gathered, done) = {
            let mut pending = pending.lock().unwrap_or_else(PoisonError::into_inner);
            pending.replies[index].1 = Some(reply);
            pending.left -= 1;
            if pending.left > 0 {
                return;
            }
            let Some(done) = pending.done.take() else { return };
            let mut gathered = Gathered {
                id: pending.id,
                answers: Vec::new(),
                failures: Vec::new(),
                starting: pending.starting.take(),
            };
            for (server, reply) in std::mem::take(&mut pending.replies) {
                match reply {
                    Some(Ok(answer)) => gathered.answers.push((server, answer)),
                    Some(Err(failure)) => gathered.failures.push((server, failure)),
                    // Every server has replied by now.
                    None => {}
                }
            }
            (gathered, done)
        };
        done(gathered);
    }
}

/// Nobody attached here does this.
pub(crate) fn nobody_offers(feature: Feature) -> anyhow::Error {
    anyhow::anyhow!("No language server here offers {}", feature.label())
}

impl LspPlugin {
    pub fn new() -> Self {
        Self::default()
    }

    /// Marks this buffer due and restarts the wait for the typing to stop.
    fn ask_when_settled(&mut self, buffer_id: BufferId, dispatch: &DispatchBus) {
        self.mark_due([buffer_id]);
        self.settling.arm(dispatch);
    }

    /// Marks these buffers' diagnostics and hints to be asked for at the next quiet moment.
    fn mark_due(&mut self, buffer_ids: impl IntoIterator<Item = BufferId>) {
        for buffer_id in buffer_ids {
            self.diagnostics.due(buffer_id);
            self.stale_hints.insert(buffer_id);
            self.tokens.due(buffer_id);
        }
    }

    /// Asks everything marked due, unless newer editing has already superseded this wait.
    fn on_settled(&mut self, generation: &u64, ctx: &mut CtxMut<'_, Global>) -> anyhow::Result<()> {
        if self.settling.is_current(*generation) {
            self.pull_due_diagnostics(ctx);
            self.pull_due_hints(ctx);
            self.pull_due_tokens(ctx);
        }
        Ok(())
    }

    fn on_buffer_opened(
        &mut self,
        buffer_id: &BufferId,
        ctx: &mut CtxMut<'_, Global>,
    ) -> anyhow::Result<()> {
        self.not_installed.remove(buffer_id);
        let Some(buffer_arc) = ctx.buffers().get(*buffer_id) else {
            return Ok(());
        };
        let (path, language, version, rope) = {
            let buffer = buffer_arc.read();
            let BufferSource::File { path, load } = buffer.source() else {
                // A scratch buffer has no URI to name.
                return Ok(());
            };
            // The client's text is the server's truth for a URI, so a partial load is not sent.
            if !matches!(load, FileLoad::Complete) {
                tracing::trace!(path = %path.display(), "not telling servers about a partial load");
                return Ok(());
            }
            let Some(language) = buffer.language() else {
                return Ok(());
            };
            (
                path.clone(),
                Arc::clone(&language.config),
                document_version(buffer.history().mutation_epoch()),
                buffer.rope().clone(),
            )
        };

        let configured = config::servers_for(ctx.runtime(), language.name());
        if configured.is_empty() {
            return Ok(());
        }
        let language_id = language.language_id.as_deref().unwrap_or(language.name()).to_owned();

        // Servers report diagnostics against their own canonical path.
        let path = path.canonicalize().unwrap_or(path);
        // A file the servers already hold must not be announced twice.
        let already_open = !self.buffers_for_path(&path).is_empty();

        // Document URIs are canonical, so the root they sit under has to be too, or the
        // server is handed files that fall outside the workspace it was given.
        let editor_root = ctx.cwd().to_path_buf();
        let editor_root = editor_root.canonicalize().unwrap_or(editor_root);
        let uri = uri::from_path(&path);
        let mut started = Vec::new();
        let mut not_installed = Vec::new();
        for server in configured {
            let name = server.name().to_owned();
            let attached = ServerKey { name, root: server.root_for(&path, &editor_root) };
            match self.servers.ensure_started(&attached, &server, ctx.dispatch(), ctx.watcher()) {
                Ok(true) => {
                    tracing::info!(
                        server = %attached.name,
                        root = %attached.root.display(),
                        "starting language server"
                    );
                    self.reannounce(&attached, ctx.buffers());
                }
                Ok(false) => {}
                // Told when the user asks for something: a language can name servers nobody has.
                Err(StartError::NotInstalled { command }) => {
                    tracing::info!(server = %attached.name, "not started: {command} is not installed");
                    not_installed.push(format!("{} (`{command}`)", attached.name));
                    continue;
                }
                Err(err) => {
                    let reason =
                        format!("Could not start {}: {}", attached.name, with_causes(&err));
                    tracing::error!("{reason}");
                    if self.reported_start_failures.insert(attached.clone()) {
                        ctx.dispatch()
                            .dispatch_event::<UserNotification>(Notification::error(reason));
                    }
                    continue;
                }
            }
            if !already_open {
                self.servers.notify(
                    &attached,
                    Notice::DidOpen {
                        uri: uri.clone(),
                        language_id: language_id.clone(),
                        version,
                        text: rope.clone(),
                    },
                );
            }
            started.push(attached);
        }
        if started.is_empty() {
            if !not_installed.is_empty() {
                self.not_installed.insert(*buffer_id, not_installed);
            }
            return Ok(());
        }

        // Servers do not republish for a document they already hold.
        for (provider, diagnostics) in self.diagnostics.stored(&path) {
            diagnostic::apply(&mut buffer_arc.write(), provider, diagnostics);
        }

        self.tracked.insert(
            *buffer_id,
            TrackedBuffer { uri, path: path.clone(), language_id, servers: started },
        );
        self.sent.insert(path, Held { text: rope, version });
        // A pull-model server says nothing until asked.
        self.ask_when_settled(*buffer_id, ctx.dispatch());
        Ok(())
    }

    fn on_buffer_closed(&mut self, buffer_id: &BufferId) -> anyhow::Result<()> {
        let servers = self.close_document(buffer_id);
        self.stop_unused(&servers);
        Ok(())
    }

    /// Close the old URI before opening a new one, deferring shutdown so both can use one server.
    fn close_document(&mut self, buffer_id: &BufferId) -> Vec<ServerKey> {
        self.edited_by.remove(buffer_id);
        self.not_installed.remove(buffer_id);
        self.forget_tokens(*buffer_id);
        let Some(closed) = self.tracked.remove(buffer_id) else {
            return Vec::new();
        };
        let asked: Vec<(ServerKey, i64)> = self
            .in_flight_hints
            .iter()
            .filter(|((_, asked_for), _)| asked_for == buffer_id)
            .map(|((server, _), id)| (server.clone(), *id))
            .collect();
        for (server, id) in asked {
            self.servers.cancel(&server, id);
            self.in_flight_hints.remove(&(server, *buffer_id));
        }
        if !self.buffers_for_path(&closed.path).is_empty() {
            return Vec::new();
        }

        self.diagnostics.forget_file(&closed.path);
        self.sent.remove(&closed.path);
        for attached in &closed.servers {
            self.servers.notify(attached, Notice::DidClose { uri: closed.uri.clone() });
        }
        closed.servers
    }

    fn stop_unused(&mut self, servers: &[ServerKey]) {
        for attached in servers {
            if !self.tracked.values().any(|tracked| tracked.servers.contains(attached)) {
                tracing::info!(server = %attached.name, "last document closed; winding down");
                self.servers.shutdown(attached);
                self.forget(attached);
            }
        }
    }

    /// Drops everything held on behalf of a server that is no longer there.
    fn forget(&mut self, attached: &ServerKey) {
        self.capabilities.remove(attached);
        self.ready.remove(attached);
        self.diagnostics.forget_comparisons(attached);
        self.in_flight.retain(|(server, _, _), _| server != attached);
        self.showing_signature.retain(|_, server| server != attached);
        self.in_flight_workspace_symbols.retain(|(_, server), _| server != attached);
        self.in_flight_hints.retain(|(server, _), _| server != attached);
        self.tokens.forget_server(attached);
        self.in_flight_diagnostics.retain(|(server, _), _| server != attached);
        self.in_flight_documentation.retain(|_, (server, _)| server != attached);
    }

    /// Tells a server that has just started about the documents that were already open.
    fn reannounce(&mut self, attached: &ServerKey, buffers: &BufferReads) {
        let open: Vec<(BufferId, String, String)> = self
            .tracked
            .iter()
            .filter(|(_, tracked)| tracked.servers.contains(attached))
            .map(|(buffer_id, tracked)| {
                (*buffer_id, tracked.uri.clone(), tracked.language_id.clone())
            })
            .collect();
        for (buffer_id, uri, language_id) in open {
            let Some(buffer_arc) = buffers.get(buffer_id) else {
                continue;
            };
            let notice = {
                let buffer = buffer_arc.read();
                Notice::DidOpen {
                    uri,
                    language_id,
                    version: document_version(buffer.history().mutation_epoch()),
                    text: buffer.rope().clone(),
                }
            };
            self.servers.notify(attached, notice);
        }
    }

    fn on_buffer_edited(
        &mut self,
        edit: &BufferEdit,
        ctx: &mut CtxMut<'_, Global>,
    ) -> anyhow::Result<()> {
        self.note_author(edit);
        self.describe_edit(edit, ctx.buffers())?;
        self.hear_edit_for_command(edit, ctx.dispatch());
        self.ask_when_settled(edit.buffer_id, ctx.dispatch());
        self.maybe_ask_for_signature(edit, ctx);
        self.maybe_ask_for_completion(edit, ctx);
        Ok(())
    }

    /// Tells every server what this edit did, in whichever shape each asked for.
    fn describe_edit(&mut self, edit: &BufferEdit, buffers: &BufferReads) -> anyhow::Result<()> {
        let Some(tracked) = self.tracked.get(&edit.buffer_id) else {
            return Ok(());
        };
        let Some(buffer_arc) = buffers.get(edit.buffer_id) else {
            return Ok(());
        };
        let uri = tracked.uri.clone();
        let path = tracked.path.clone();
        let version = document_version(edit.version);
        let servers = tracked.servers.clone();

        // Built from what the servers were last told; the buffer may already hold later edits.
        let held = self.sent.get(&path).map(|held| held.text.clone()).unwrap_or_default();
        let mut now = held.clone();
        let described = edit.changes.apply(&mut now);
        // Also false for a second buffer on this file: the servers hold one document for both.
        if !described {
            tracing::debug!(
                path = %path.display(),
                "edit does not describe the text the servers hold; resending the document"
            );
            now = buffer_arc.read().rope().clone();
        }

        // Built once and only if somebody wants it: two servers on one buffer that both take
        // edits should not convert the same changeset twice, and one that takes the whole
        // document should not pay for a conversion nobody sends.
        let mut edits: Option<Option<Vec<TextDocumentContentChangePartial>>> = None;
        for attached in servers {
            let changes = match self.sync_kind(&attached) {
                // Told nothing, because it asked for nothing.
                Sync::None => continue,
                // `None` back from the conversion is an edit LSP cannot name — cutting a
                // `\r\n` in half — and the whole document is the only honest answer to it.
                Sync::Incremental if described => edits
                    .get_or_insert_with(|| sync::incremental(&held, &now, &edit.changes))
                    .clone(),
                // Whole document, which is always a legal `contentChanges` entry.
                Sync::Full | Sync::Incremental => None,
            };
            self.servers.notify(
                &attached,
                Notice::DidChange { uri: uri.clone(), version, text: now.clone(), changes },
            );
        }

        // Only now: every conversion above reads the text as it was before this edit.
        self.sent.insert(path, Held { text: now, version });
        Ok(())
    }

    /// Asks `server` what the call under one window's cursor takes.
    pub(crate) fn ask_signature_help(
        &mut self,
        buffer_id: BufferId,
        typed_in: Option<ModeId>,
        server: ServerKey,
        ctx: &mut CtxMut<'_, InWindow>,
    ) {
        let window_id = ctx.window_id();
        let Some(at) = self.selected(buffer_id, ctx.read_only()) else { return };
        let Some(tracked) = self.tracked.get(&buffer_id) else { return };
        if let Some(buffer) = ctx.buffers().get(buffer_id) {
            let version = buffer.read().history().mutation_epoch();
            self.signature_asked_at.insert(window_id, (buffer_id, version, at.offset));
        }
        let params = SignatureHelpParams {
            context: None,
            text_document_position_params: tracked.at(at.position),
            work_done_progress_params: WorkDoneProgressParams::default(),
        };
        let dispatch = ctx.dispatch().clone();
        // Asked on every keystroke inside a call, so "nobody here offers that" and "the
        // server has gone" are ordinary here rather than worth a toast on each `(`.
        let _ = self.ask_one::<SignatureHelpRequest>(
            &dispatch,
            window_id,
            buffer_id,
            &server,
            params,
            |asked_id| {
                let dispatch = dispatch.clone();
                let server = server.clone();
                Box::new(move |result| {
                    dispatch.dispatch_event_in::<SignatureResolved>(
                        window_id,
                        ResolvedSignature {
                            asked_id,
                            server,
                            buffer_id,
                            signature: signature::from_wire(result),
                            typed_in,
                        },
                    );
                })
            },
        );
    }

    /// Whether the servers have been told `path` holds `text`, so an answer about it is current.
    pub(crate) fn servers_hold(&self, path: &Path, text: &Rope) -> bool {
        self.sent.get(path).is_some_and(|held| held.text == *text)
    }

    /// How `attached` asked to be told about edits. A server that has not finished its
    /// handshake has not said, and the protocol's own default is the whole document.
    fn sync_kind(&self, attached: &ServerKey) -> Sync {
        self.capabilities.get(attached).map_or(Sync::Full, |caps| caps.sync)
    }

    /// Tells the servers the file was saved.
    fn on_buffer_saved(
        &mut self,
        saved: &SavedFile,
        ctx: &mut CtxMut<'_, Global>,
    ) -> anyhow::Result<()> {
        let buffer_id = &saved.buffer_id;
        let Some(buffer) = ctx.buffers().get(*buffer_id) else { return Ok(()) };
        if !saved.is_current(&buffer.read()) {
            return Ok(());
        }
        if let Some(tracked) = self.tracked.get(buffer_id) {
            if tracked.path != canonical(&saved.path) {
                let servers = self.close_document(buffer_id);
                {
                    let mut buffer = buffer.write();
                    buffer.marks_mut().drop_namespace::<diagnostic::Diagnostics>();
                    buffer.marks_mut().drop_namespace::<inlay::Hints>();
                    buffer.marks_mut().drop_namespace::<semantic::Tokens>();
                }
                let opened = self.on_buffer_opened(buffer_id, ctx);
                self.stop_unused(&servers);
                opened?;
            }
        } else {
            self.on_buffer_opened(buffer_id, ctx)?;
        }
        let Some(tracked) = self.tracked.get(buffer_id) else {
            return Ok(());
        };
        let uri = tracked.uri.clone();
        for attached in tracked.servers.clone() {
            self.servers.notify(&attached, Notice::DidSave { uri: uri.clone() });
        }
        Ok(())
    }

    fn on_server_capabilities(
        &mut self,
        learned: &LearnedCapabilities,
        ctx: &mut CtxMut<'_, Global>,
    ) -> anyhow::Result<()> {
        let attached = learned.server.clone();
        let offer = learned.capabilities.semantic_tokens.as_ref();
        self.learn_token_offer(&attached, offer, ctx.runtime());
        self.capabilities.insert(attached.clone(), learned.capabilities.clone());
        // The first moment this server can be asked anything.
        self.ask_again(&attached, ctx);
        let started = Started::new(attached.name.clone(), self.buffers_attached_to(&attached));
        ctx.dispatch().dispatch_event::<ServerStarted>(started);
        Ok(())
    }

    /// Asks `server` alone `R` if it is attached to `buffer_id` and offers it, reporting a failure.
    fn ask_one<R: FeatureRequest>(
        &mut self,
        dispatch: &DispatchBus,
        window_id: WindowId,
        buffer_id: BufferId,
        server: &ServerKey,
        params: R::Params,
        mut answer: impl FnMut(i64) -> OnResult,
    ) -> anyhow::Result<()> {
        self.ask_each::<R>(
            window_id,
            buffer_id,
            |attached, _| attached == server,
            params,
            |attached, asked_id| {
                let take = answer(asked_id);
                let dispatch = dispatch.clone();
                let server_name = attached.name.clone();
                Box::new(move |reply| match reply {
                    Ok(result) => take(result),
                    Err(failure) => Self::report_failure(&dispatch, &server_name, &failure),
                })
            },
        )
    }

    /// Asks `R` of each server on `buffer_id` offering it that `which` passes; replies to `answer`.
    fn ask_each<R: FeatureRequest>(
        &mut self,
        window_id: WindowId,
        buffer_id: BufferId,
        which: impl Fn(&ServerKey, &Capabilities) -> bool,
        params: R::Params,
        mut answer: impl FnMut(&ServerKey, i64) -> OnAnswer,
    ) -> anyhow::Result<()> {
        let feature = R::FEATURE;
        // A window has one question of each kind out per server: asking again takes back every
        // server's last, including one not asked this time. Keyed by window, so a second pane
        // does not take back the first pane's question. Before anything that can fail, as in
        // `ask_all`: a question that cannot be asked still replaces the last.
        self.supersede(feature, window_id);
        let Some(tracked) = self.tracked.get(&buffer_id) else {
            return Err(anyhow::anyhow!(self.why_unwatched(buffer_id)));
        };
        let servers: Vec<ServerKey> = tracked.servers.clone();
        let asked: Vec<ServerKey> = servers
            .iter()
            .filter(|attached| {
                self.capabilities
                    .get(*attached)
                    .is_some_and(|caps| feature.offered_by(caps) && which(attached, caps))
            })
            .cloned()
            .collect();
        if asked.is_empty() {
            return Err(self.why_not(&servers, feature));
        }

        for attached in asked {
            let asked_id = self.servers.next_request_id();
            // The id stays until this window asks this feature again.
            let request = DocumentRequest { buffer_id, id: asked_id };
            self.in_flight.insert((attached.clone(), feature, window_id), request);
            let reply = answer(&attached, asked_id);
            self.servers.request::<R>(&attached, asked_id, &params, reply);
        }
        Ok(())
    }

    /// Asks `R` of every server on `buffer_id` offering it, handing `done` every answer at the end.
    pub(crate) fn ask_all<R: FeatureRequest, T: Send + 'static>(
        &mut self,
        window_id: WindowId,
        buffer_id: BufferId,
        params: R::Params,
        read: impl Fn(&ServerKey, Value) -> T + Send + std::marker::Sync + 'static,
        done: impl FnOnce(Gathered<T>) + Send + 'static,
    ) -> anyhow::Result<()> {
        let feature = R::FEATURE;
        // Before anything that can fail: a question that cannot be asked still replaces the last.
        self.supersede(feature, window_id);
        let Some(tracked) = self.tracked.get(&buffer_id) else {
            return Err(anyhow::anyhow!(self.why_unwatched(buffer_id)));
        };
        let servers: Vec<ServerKey> = tracked.servers.clone();
        let asked: Vec<ServerKey> = servers
            .iter()
            .filter(|attached| self.server_offers(attached, feature))
            .cloned()
            .collect();
        if asked.is_empty() {
            return Err(self.why_not(&servers, feature));
        }
        let unknown = servers.iter().filter(|attached| !self.capabilities.contains_key(*attached));
        let starting = still_starting(unknown).cloned();

        self.next_gather += 1;
        let id = self.next_gather;
        self.gathers.insert((feature, window_id), DocumentRequest { buffer_id, id });

        // Counted in full before anything is sent: a server that has gone replies inside
        // `request`, and must not look like the last one.
        let pending = Arc::new(Mutex::new(Pending {
            id,
            starting,
            replies: asked.iter().map(|attached| (attached.clone(), None)).collect(),
            left: asked.len(),
            done: Some(done),
        }));
        let read = Arc::new(read);
        for (index, attached) in asked.into_iter().enumerate() {
            let asked_id = self.servers.next_request_id();
            let request = DocumentRequest { buffer_id, id: asked_id };
            self.in_flight.insert((attached.clone(), feature, window_id), request);
            let pending = Arc::clone(&pending);
            let read = Arc::clone(&read);
            let server = attached.clone();
            self.servers.request::<R>(
                &attached,
                asked_id,
                &params,
                Box::new(move |reply| {
                    let reply = reply.map(|result| read(&server, result));
                    Pending::record(&pending, index, reply);
                }),
            );
        }
        Ok(())
    }

    /// Takes back `window_id`'s last `feature` question, from every server, whether or not it
    /// was answered, so nothing it gathers is acted on.
    pub(crate) fn supersede(&mut self, feature: Feature, window_id: WindowId) {
        self.withdraw(|asked, asked_by, _| asked == feature && asked_by == window_id);
    }

    /// Whether `id` is still `window_id`'s latest `feature` gather. Taking it answers it, so a
    /// second delivery is not acted on.
    pub(crate) fn take_gathered(&mut self, feature: Feature, window_id: WindowId, id: u64) -> bool {
        if self.gathers.get(&(feature, window_id)).map(|request| request.id) != Some(id) {
            return false;
        }
        self.gathers.remove(&(feature, window_id));
        true
    }

    /// Why there is no server to ask about `buffer_id`.
    fn why_unwatched(&self, buffer_id: BufferId) -> String {
        match self.not_installed.get(&buffer_id) {
            Some(servers) => {
                format!("This file's language servers are not installed: {}", servers.join(", "))
            }
            None => "No language server is watching this file".to_string(),
        }
    }

    /// Tells the user why what they asked of `buffer_id` has no server to answer it.
    pub(crate) fn say_unwatched(&self, buffer_id: BufferId, dispatch: &DispatchBus) {
        dispatch
            .dispatch_event::<UserNotification>(Notification::error(self.why_unwatched(buffer_id)));
    }

    /// Why nothing was asked: a server that has not finished starting has not said what it does,
    /// which is a different answer from one that has said it cannot.
    fn why_not(&self, attached: &[ServerKey], feature: Feature) -> anyhow::Error {
        if let Some(key) = still_starting(attached) {
            return anyhow::anyhow!("{} is still starting", key.name);
        }
        // A stopped server is the reason only when no attached server is running to ask.
        if attached.iter().any(|key| self.servers.is_running(key)) {
            return nobody_offers(feature);
        }
        match attached.first() {
            Some(key) => anyhow::anyhow!("{} is not running", key.name),
            None => nobody_offers(feature),
        }
    }

    /// Where the primary selection is in `buffer_id`, in each shape a request wants it.
    fn selected(&self, buffer_id: BufferId, ctx: Ctx<'_, InWindow>) -> Option<Selected> {
        let editor = ctx.read_main::<Editor>()?;
        let (shown, selected) = Self::selected_in(editor);
        (shown == buffer_id).then_some(selected)
    }

    /// The buffer `editor` shows, and where its primary selection is in it.
    fn selected_in(editor: &Editor) -> (BufferId, Selected) {
        let selection = editor.document().selection();
        let buffer = editor.document().buffer().read();
        let text = buffer.rope().slice(..);
        let primary = selection.primary();
        let offset = primary.cursor(text);
        let selected = Selected {
            offset,
            position: position::char_to_position(text, offset),
            range: Range {
                start: position::char_to_position(text, primary.from()),
                end: position::char_to_position(text, primary.to()),
            },
        };
        (buffer.id(), selected)
    }

    /// Tells the user a request failed, in the words the failure deserves.
    fn report_failure(dispatch: &DispatchBus, server: &str, failure: &RequestFailed) {
        if let Some(notification) = Self::failure_notice(server, failure) {
            dispatch.dispatch_event::<UserNotification>(notification);
        }
    }

    /// What the user is told about a failed request; `None` says nothing.
    fn failure_notice(server: &str, failure: &RequestFailed) -> Option<Notification> {
        match failure {
            // The session's end tells the user once, rather than once per request it took down.
            RequestFailed::Disconnected { .. } | RequestFailed::Cancelled => None,
            failure if failure.worth_asking_again() => Some(Notification::warning(format!(
                "{server} is still busy — try again in a moment"
            ))),
            failure => Some(Notification::error(failure.to_string())),
        }
    }

    /// Whether any running server offers `feature`.
    fn any_server_offers(&self, feature: Feature) -> bool {
        self.capabilities.values().any(|caps| feature.offered_by(caps))
    }

    /// Whether `attached` said it does `feature`. A server still starting has said nothing.
    fn server_offers(&self, attached: &ServerKey, feature: Feature) -> bool {
        self.capabilities.get(attached).is_some_and(|caps| feature.offered_by(caps))
    }

    /// Whether `asked_id` is still `window_id`'s outstanding `feature` question. Taking it answers
    /// it, so it is not cancelled later.
    pub(crate) fn take_answer(
        &mut self,
        window_id: WindowId,
        feature: Feature,
        asked_id: i64,
    ) -> bool {
        let before = self.in_flight.len();
        self.in_flight.retain(|(_, asked, asked_by), request| {
            !(*asked == feature && *asked_by == window_id && request.id == asked_id)
        });
        self.in_flight.len() != before
    }

    /// Cancels matching requests and discards any answers already gathered for them.
    fn withdraw(&mut self, asked: impl Fn(Feature, WindowId, BufferId) -> bool) {
        self.gathers
            .retain(|(feature, window), request| !asked(*feature, *window, request.buffer_id));
        let withdrawn = self.in_flight.extract_if(|(_, feature, window), request| {
            asked(*feature, *window, request.buffer_id)
        });
        for ((server, _, _), request) in withdrawn {
            self.servers.cancel(&server, request.id);
        }
    }

    fn on_buffer_retargeted(
        &mut self,
        moved: &Retarget,
        ctx: &mut CtxMut<'_, Global>,
    ) -> anyhow::Result<()> {
        let buffer_id = moved.buffer_id;
        self.withdraw(|_, _, asked| asked == buffer_id);
        self.withdraw_asks(|_, asked| asked == buffer_id);
        self.signature_asked_at.retain(|_, (asked, _, _)| *asked != buffer_id);
        let windows: Vec<_> =
            self.signature_panels.iter().map(|(&id, &panel)| (id, panel)).collect();
        for (id, signature) in windows {
            let Some(mut window) = ctx.window_by_id_mut(id) else { continue };
            if window.active_buffer_id() != Some(buffer_id) {
                continue;
            }
            self.close_completion(&mut window);
            self.showing_signature.remove(&id);
            window.reach(signature, move |panel| panel.show(None, buffer_id, None));
            let hover =
                window.read_all::<hover::panel::HoverPanel>().next().map(|(handle, _)| handle);
            if let Some(hover) = hover {
                window.remove_widget(hover);
            }
        }
        Ok(())
    }

    /// Drops everything held for a closed window.
    fn on_window_closed(&mut self, window_id: &WindowId) -> anyhow::Result<()> {
        // Nobody is left to take the answers this window was waiting on.
        self.withdraw(|_, asked_by, _| asked_by == *window_id);
        self.signature_panels.remove(window_id);
        self.showing_signature.remove(window_id);
        self.signature_asked_at.remove(window_id);
        self.withdraw_docs(*window_id);
        self.withdraw_asks(|asked_by, _| asked_by == *window_id);
        Ok(())
    }

    /// Lets go of servers that have gone, and starts the loading animation if one needs it.
    fn on_status_changed(
        &mut self,
        _payload: &(),
        ctx: &mut CtxMut<'_, Global>,
    ) -> anyhow::Result<()> {
        let gone: Vec<ServerKey> = self
            .capabilities
            .keys()
            .filter(|attached| !status::server_states().is_running(attached))
            .cloned()
            .collect();
        for attached in gone {
            tracing::debug!(server = %attached.name, "no longer running; forgetting what it said");
            self.drop_hints_of(&attached, ctx.buffers());
            self.drop_tokens_of(&attached);
            self.forget(&attached);
            let stopped = Stopped::new(attached.name.clone(), self.buffers_attached_to(&attached));
            ctx.dispatch().dispatch_event::<ServerStopped>(stopped);
        }
        if self.tokens.any_due() {
            self.settling.arm(ctx.dispatch());
        }
        // A server refuses everything while it indexes; becoming ready is when to ask again,
        // each time it does.
        self.ready.retain(|attached| {
            status::server_states().state_of(attached) == Some(status::State::Ready)
        });
        let ready: Vec<ServerKey> = self
            .capabilities
            .keys()
            .filter(|attached| {
                status::server_states().state_of(attached) == Some(status::State::Ready)
                    && !self.ready.contains(*attached)
            })
            .cloned()
            .collect();
        for attached in ready {
            tracing::debug!(server = %attached.name, "ready; asking again about what it holds");
            self.ready.insert(attached.clone());
            self.ask_again(&attached, ctx);
        }
        loading::start_ticking(ctx.dispatch(), &self.ticking);
        Ok(())
    }

    /// Puts this window's loading indicator, signature panel and completion documentation in
    /// place.
    fn on_window_opened(&mut self, _: &(), ctx: &mut CtxMut<'_, InWindow>) -> anyhow::Result<()> {
        ctx.add_floating_render_only(LoadingWidget::new(), panel::LOADING_Z);
        let signature = ctx.add_floating_render_only(SignaturePanel::new(), panel::SIGNATURE_Z);
        self.signature_panels.insert(ctx.window_id(), signature);
        Ok(())
    }

    /// Every buffer holding this file; the same file can be open more than once.
    fn buffers_attached_to(&self, attached: &ServerKey) -> Vec<BufferId> {
        self.tracked
            .iter()
            .filter(|(_, tracked)| tracked.servers.contains(attached))
            .map(|(buffer_id, _)| *buffer_id)
            .collect()
    }

    fn buffers_for_path(&self, path: &Path) -> Vec<BufferId> {
        self.tracked.iter().filter(|(_, tracked)| tracked.path == path).map(|(id, _)| *id).collect()
    }
}

/// The first of `attached` that has not finished starting.
fn still_starting<'a>(attached: impl IntoIterator<Item = &'a ServerKey>) -> Option<&'a ServerKey> {
    let states = status::server_states();
    attached.into_iter().find(|key| states.state_of(key).is_some_and(|state| state.is_loading()))
}

/// Diagnostic counts for the focused buffer.
pub fn diagnostic_counts(ctx: Ctx<'_, InWindow>) -> Counts {
    diagnostic::counts_for(ctx)
}

impl Plugin for LspPlugin {
    type Requires = (CoreActionsPlugin,);

    fn setup(&mut self, registrar: &mut PluginRegistrar<'_, Self>) -> anyhow::Result<()> {
        // The servers are edited until the editor is built, so they are read as buffers open.
        registrar.catalog_mut::<ServerConfig>();

        registrar.register_formatter(format::FORMATTER);

        registrar.on::<WindowOpened>().call(Self::on_window_opened);
        registrar.on::<WindowClosed>().call(|lsp, window, _| lsp.on_window_closed(window));

        registrar.on::<BufferOpened>().call(Self::on_buffer_opened);
        registrar.on::<BufferClosed>().call(|lsp, buffer, _| lsp.on_buffer_closed(buffer));
        registrar.on::<BufferEdited>().call(Self::on_buffer_edited);
        registrar.on::<BufferRetargeted>().call(Self::on_buffer_retargeted);
        registrar.on::<BufferSaved>().call(Self::on_buffer_saved);

        registrar.on::<ServerStatusChanged>().call(Self::on_status_changed);
        registrar.on::<CapabilitiesLearned>().call(Self::on_server_capabilities);

        registrar.on::<HoverResolved>().call(Self::on_hover_resolved);
        registrar.on::<SignatureResolved>().call(Self::on_signature_resolved);
        registrar.on::<CompletionDocsWanted>().call(Self::on_completion_docs_wanted);
        registrar.on::<CompletionDocsResolved>().call(Self::on_completion_docs_resolved);
        registrar.on::<SelectionChanged>().call(Self::on_selection_changed);
        registrar.on::<GotoResolved>().call(Self::on_goto_resolved);
        registrar.on::<ReferencesResolved>().call(Self::on_references_resolved);
        registrar.on::<CodeActionsResolved>().call(Self::on_code_actions_resolved);
        registrar.on::<code_action::CodeActionResolved>().call(Self::on_code_action_resolved);
        registrar.on::<apply::EditRequested>().call(Self::apply_workspace_edit);
        registrar.on::<RenameResolved>().call(Self::apply_workspace_edit);
        registrar.on::<DocumentSymbolsResolved>().call(Self::on_document_symbols_resolved);

        registrar.on::<DiagnosticsPublished>().call(Self::on_diagnostics_published);
        registrar.on::<DiagnosticsReported>().call(Self::on_diagnostics_reported);
        registrar.on::<DiagnosticsStale>().call(Self::on_diagnostics_stale);
        registrar.on::<settle::Settled>().call(Self::on_settled);
        registrar.on::<CompletionResolved>().call(Self::on_completion_resolved);
        registrar.on::<CompletionImportsResolved>().call(Self::on_completion_imports_resolved);
        registrar.on::<HintsResolved>().call(Self::on_hints_resolved);
        registrar.on::<HintsStale>().call(Self::on_hints_stale);
        registrar.on::<TokensResolved>().call(Self::on_tokens_resolved);
        registrar.on::<TokensStale>().call(Self::on_tokens_stale);
        registrar.on::<extension::AskResolved>().call(Self::on_ask_resolved);

        registrar.register_decoration("lsp.diagnostics", DiagnosticDecorationProvider);
        registrar.register_decoration("lsp.tokens", TokenDecoration);
        registrar.register_layout("lsp.diagnostic_lines", DiagnosticLineLayout);
        registrar.register_layout("lsp.inlay_hints", inlay::InlayLayout);
        registrar.register_gutter("lsp.diagnostics", DiagnosticGutter);

        // The prompt's and the pickers' own keys.
        let layer = registrar.default_keys();
        layer.bind::<rename::RenameMode>().action::<rename::ConfirmRename>().keys("Enter");
        layer.bind::<rename::RenameMode>().action::<rename::CancelRename>().keys("Esc");

        layer
            .bind::<references::ReferencesMode>()
            .action::<references::OpenSelectedReference>()
            .keys("Enter");
        layer
            .bind::<references::ReferencesMode>()
            .action::<references::NextReferenceItem>()
            .keys("Down");
        layer
            .bind::<references::ReferencesMode>()
            .action::<references::PrevReferenceItem>()
            .keys("Up");
        layer
            .bind::<references::ReferencesMode>()
            .action::<references::CancelReferences>()
            .keys("Esc");

        // One mode serves both symbol searches.
        layer.bind::<symbol::SymbolsMode>().action::<symbol::OpenSelectedSymbol>().keys("Enter");
        layer.bind::<symbol::SymbolsMode>().action::<symbol::NextSymbolItem>().keys("Down");
        layer.bind::<symbol::SymbolsMode>().action::<symbol::PrevSymbolItem>().keys("Up");
        layer.bind::<symbol::SymbolsMode>().action::<symbol::CancelSymbols>().keys("Esc");

        layer
            .bind::<code_action::CodeActionsMode>()
            .action::<code_action::ApplySelectedCodeAction>()
            .keys("Enter");
        layer
            .bind::<code_action::CodeActionsMode>()
            .action::<code_action::NextCodeActionItem>()
            .keys("Down");
        layer
            .bind::<code_action::CodeActionsMode>()
            .action::<code_action::PrevCodeActionItem>()
            .keys("Up");
        layer
            .bind::<code_action::CodeActionsMode>()
            .action::<code_action::CancelCodeActions>()
            .keys("Esc");

        Ok(())
    }
}

#[cfg(test)]
mod tests;
