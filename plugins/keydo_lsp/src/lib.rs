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
mod tests {
    use gen_lsp_types::DefinitionParams;
    use gen_lsp_types::HoverParams;
    use gen_lsp_types::PartialResultParams;
    use gen_lsp_types::TextEdit;
    use keydo_core::buffer::core::Buffer;
    use keydo_core::buffer::core::FileLoad;
    use keydo_core::config::EditorConfig;
    use keydo_core::dispatch::DispatchMessage;
    use keydo_core::dispatch::DispatchSink;
    use keydo_core::event::Event;
    use keydo_core::mode::ModeId;
    use keydo_core::test::engine;
    use keydo_core::test::engine::Recorder;
    use keydo_core::test::engine::Stage;
    use keydo_core::transaction::Transaction;
    use ropey::Rope;
    use tokio::sync::mpsc::UnboundedReceiver;

    use super::*;
    use crate::apply::ResolvedEdit;
    use crate::servers::Outbound;
    use crate::wire::workspace::Change;
    use crate::wire::workspace::WorkspaceEdit;

    const WINDOW: WindowId = WindowId::new(1);
    const BUFFER: BufferId = BufferId::new(1);
    const OTHER_BUFFER: BufferId = BufferId::new(2);

    /// A bus that goes nowhere.
    struct Silent;

    impl DispatchSink for Silent {
        fn dispatch(&self, _message: DispatchMessage) {}
    }

    pub(super) fn silent() -> DispatchBus {
        DispatchBus::new(Arc::new(Silent))
    }

    /// A runtime showing only an empty scratch buffer, for handlers that write to the store,
    /// its dispatches kept by `recorder`.
    pub(super) fn bare_stage(recorder: &Arc<Recorder>) -> Stage {
        let scratch = Buffer::from_rope_with_source(
            BufferSource::Memory { name: "scratch".into() },
            Rope::new(),
            None,
        );
        Stage::new(engine::env(EditorConfig::default()), scratch, Arc::clone(recorder) as _)
    }

    /// The `E` payloads among what `recorder` was handed since last asked.
    pub(super) fn heard<E: Event>(recorder: &Recorder) -> Vec<E::Payload> {
        recorder.take_events::<E>()
    }

    /// What a handler reads of a store holding `buffer`.
    pub(super) fn reads_holding(buffer: Buffer) -> BufferReads {
        let stage = Stage::new(engine::env(EditorConfig::default()), buffer, Arc::new(Silent));
        stage.read_only(|ctx| ctx.buffers().clone())
    }

    /// The start of `/work/a.py`, where the tests' questions are asked.
    fn at_start() -> TextDocumentPositionParams {
        let text_document = TextDocumentIdentifier { uri: Uri("file:///work/a.py".into()) };
        TextDocumentPositionParams { text_document, position: Position::new(0, 0) }
    }

    pub(super) fn signature_question() -> SignatureHelpParams {
        SignatureHelpParams {
            context: None,
            text_document_position_params: at_start(),
            work_done_progress_params: WorkDoneProgressParams::default(),
        }
    }

    pub(super) fn hover_question() -> HoverParams {
        HoverParams {
            text_document_position_params: at_start(),
            work_done_progress_params: WorkDoneProgressParams::default(),
        }
    }

    pub(super) fn definition_question() -> DefinitionParams {
        DefinitionParams {
            text_document_position_params: at_start(),
            work_done_progress_params: WorkDoneProgressParams::default(),
            partial_result_params: PartialResultParams::default(),
        }
    }

    pub(super) fn key(name: &str) -> ServerKey {
        ServerKey { name: name.into(), root: PathBuf::from("/work") }
    }

    /// Tracks `path` in `buffer_id` against `servers`, the way a `didOpen` would have.
    pub(super) fn track(
        plugin: &mut LspPlugin,
        buffer_id: BufferId,
        path: &str,
        servers: Vec<ServerKey>,
    ) {
        let path = PathBuf::from(path);
        plugin.tracked.insert(
            buffer_id,
            TrackedBuffer { uri: uri::from_path(&path), path, language_id: "rust".into(), servers },
        );
    }

    /// Everything the editor has sent a server so far.
    pub(super) fn sent(received: &mut UnboundedReceiver<Outbound>) -> Vec<Outbound> {
        let mut out = Vec::new();
        while let Ok(outbound) = received.try_recv() {
            out.push(outbound);
        }
        out
    }

    pub(super) fn notices(received: &mut UnboundedReceiver<Outbound>) -> Vec<Notice> {
        sent(received)
            .into_iter()
            .filter_map(|outbound| match outbound {
                Outbound::Notice(notice) => Some(notice),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn every_buffer_holding_a_file_is_found() {
        let mut plugin = LspPlugin::default();
        track(&mut plugin, BUFFER, "/work/a.rs", vec![key("rust-analyzer")]);
        track(&mut plugin, OTHER_BUFFER, "/work/a.rs", vec![key("rust-analyzer")]);
        track(&mut plugin, BufferId::new(3), "/work/b.rs", vec![key("rust-analyzer")]);

        let mut found = plugin.buffers_for_path(Path::new("/work/a.rs"));
        found.sort_unstable();
        assert_eq!(found, [BUFFER, OTHER_BUFFER]);
        assert_eq!(plugin.buffers_for_path(Path::new("/work/c.rs")), Vec::<BufferId>::new());
    }

    #[test]
    fn a_file_is_closed_once_the_last_buffer_holding_it_goes() {
        let mut plugin = LspPlugin::default();
        let mut received = plugin.servers.connect(key("rust-analyzer"));
        track(&mut plugin, BUFFER, "/work/a.rs", vec![key("rust-analyzer")]);
        track(&mut plugin, OTHER_BUFFER, "/work/a.rs", vec![key("rust-analyzer")]);

        plugin.on_buffer_closed(&BUFFER).expect("closes");
        assert!(notices(&mut received).is_empty(), "the other buffer still holds the file");

        plugin.on_buffer_closed(&OTHER_BUFFER).expect("closes");
        assert_eq!(
            notices(&mut received),
            [Notice::DidClose { uri: uri::from_path(Path::new("/work/a.rs")) }]
        );
    }

    #[test]
    fn the_last_document_closing_winds_the_server_down() {
        let mut plugin = LspPlugin::default();
        let mut received = plugin.servers.connect(key("rust-analyzer"));
        plugin.capabilities.insert(key("rust-analyzer"), Capabilities::default());
        let request = DocumentRequest { buffer_id: BUFFER, id: 7 };
        plugin.in_flight.insert((key("rust-analyzer"), Feature::Hover, WINDOW), request);
        track(&mut plugin, BUFFER, "/work/a.rs", vec![key("rust-analyzer")]);
        track(&mut plugin, OTHER_BUFFER, "/work/b.rs", vec![key("rust-analyzer")]);

        plugin.on_buffer_closed(&BUFFER).expect("closes");
        assert!(plugin.servers.is_running(&key("rust-analyzer")), "b.rs is open");
        assert!(plugin.capabilities.contains_key(&key("rust-analyzer")));

        plugin.on_buffer_closed(&OTHER_BUFFER).expect("closes");
        assert!(!plugin.servers.is_running(&key("rust-analyzer")));
        assert!(plugin.capabilities.is_empty(), "a server that is gone offers nothing");
        assert!(plugin.in_flight.is_empty(), "nothing is waiting on a connection that has gone");
        assert!(matches!(sent(&mut received).last(), Some(Outbound::Shutdown)));
    }

    /// Applies incremental `contentChanges` to a server's copy of a document.
    pub(super) fn replay(server: &mut Rope, changes: &[TextDocumentContentChangePartial]) {
        for change in changes {
            let at = |position: Position| {
                position::position_to_char(server.slice(..), position)
                    .expect("a position the server can find")
            };
            let (from, to) = (at(change.range.start), at(change.range.end));
            server.remove(from..to);
            server.insert(from, &change.text);
        }
    }

    #[test]
    fn a_queued_edit_is_described_against_the_text_the_server_holds() {
        // The buffer already holds both edits before either is handed over.
        let start = Rope::from_str("abc\ndef\n");
        let first = Transaction::change(&start, [(5, 6, None)].into_iter());
        let mut after_first = start.clone();
        assert!(first.apply(&mut after_first), "the first edit applies");
        let second = Transaction::change(&after_first, [(0, 0, Some("XX".into()))].into_iter());
        let mut after_both = after_first.clone();
        assert!(second.apply(&mut after_both), "the second applies to what the first left");

        let recorder = Arc::new(Recorder::default());
        let stage = bare_stage(&recorder);
        let buffers = Arc::clone(stage.env().buffers());
        let buffer = Buffer::from_rope_with_source(
            BufferSource::File { path: PathBuf::from("/work/a.rs"), load: FileLoad::Complete },
            after_both.clone(),
            None,
        );
        let buffer_id = buffer.id();
        let _handle = engine::insert(&buffers, buffer);

        let mut plugin = LspPlugin::default();
        let mut received = plugin.servers.connect(key("rust-analyzer"));
        plugin.capabilities.insert(
            key("rust-analyzer"),
            Capabilities { sync: Sync::Incremental, ..Capabilities::default() },
        );
        track(&mut plugin, buffer_id, "/work/a.rs", vec![key("rust-analyzer")]);
        plugin.sent.insert(PathBuf::from("/work/a.rs"), Held { text: start.clone(), version: 0 });

        for (version, changes) in [(1, first.changes()), (2, second.changes())] {
            let edit = BufferEdit::new(
                buffer_id,
                changes.clone(),
                version,
                Some(WINDOW),
                Some(ModeId::new("test.insert")),
            );
            stage.read_only(|ctx| plugin.describe_edit(&edit, ctx.buffers())).expect("describes");
        }

        let mut server = start.clone();
        for notice in notices(&mut received) {
            let Notice::DidChange { changes: Some(changes), .. } = notice else {
                panic!("a server taking edits is sent edits, not the document");
            };
            replay(&mut server, &changes);
        }

        assert_eq!(
            server.to_string(),
            after_both.to_string(),
            "the server ends up where the buffer is"
        );
    }

    #[test]
    fn a_renamed_file_is_found_through_a_symlink() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let real = dir.path().join("real");
        std::fs::create_dir(&real).expect("the real dir");
        std::fs::write(real.join("foo.rs"), "fn main() {}\n").expect("the file");
        let link = dir.path().join("link");
        std::os::unix::fs::symlink(&real, &link).expect("a symlink");

        // Opened through the link, tracked under the canonical path, as the editor does it.
        let recorder = Arc::new(Recorder::default());
        let mut stage = bare_stage(&recorder);
        let buffers = Arc::clone(stage.env().buffers());
        let buffer = Buffer::from_rope_with_source(
            BufferSource::File { path: link.join("foo.rs"), load: FileLoad::Complete },
            Rope::from_str("fn main() {}\n"),
            None,
        );
        let buffer_id = buffer.id();
        let handle = engine::insert(&buffers, buffer);
        let canonical_from = real.join("foo.rs").canonicalize().expect("it exists");

        let mut plugin = LspPlugin::default();
        let mut received = plugin.servers.connect(key("rust-analyzer"));
        track(
            &mut plugin,
            buffer_id,
            canonical_from.to_str().expect("utf-8"),
            vec![key("rust-analyzer")],
        );

        let held = Held { text: Rope::from_str("fn main() {}\n"), version: 0 };
        plugin.sent.insert(canonical_from.clone(), held.clone());

        let to = real.join("bar.rs");
        let moving = buffers.under(&canonical_from);
        std::fs::rename(&canonical_from, &to).expect("the rename");
        stage.handle_windowless(|ctx| plugin.reopen_renamed(&to, &moving, ctx));

        let canonical_to = to.canonicalize().expect("it exists now");
        assert_eq!(
            plugin.sent.get(&canonical_to),
            Some(&held),
            "and so did the record of what the servers hold, or the next edit has nothing \
             to describe itself against and resends the whole file"
        );
        assert!(!plugin.sent.contains_key(&canonical_from), "leaving nothing under the old name");
        assert_eq!(
            plugin.tracked.get(&buffer_id).expect("still tracked").path,
            canonical_to,
            "the plugin followed the file"
        );
        let buffer = buffers.get_from_handle(&handle);
        assert!(
            matches!(buffer.read().source(), BufferSource::File { path, .. } if *path == canonical_to),
            "and so did the buffer, which is what stops it saving to the old name"
        );
        assert_eq!(
            notices(&mut received).len(),
            2,
            "closed under one name, opened under the other"
        );
    }

    #[test]
    fn an_edit_made_before_its_file_is_renamed_reaches_the_server_once() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let from = dir.path().canonicalize().expect("it exists").join("a.rs");
        let to = from.with_file_name("b.rs");
        let start = Rope::from_str("let count = 1;\n");
        std::fs::write(&from, start.to_string()).expect("the file");

        let recorder = Arc::new(Recorder::default());
        let mut stage = bare_stage(&recorder);
        let buffers = Arc::clone(stage.env().buffers());
        let buffer = Buffer::from_rope_with_source(
            BufferSource::File { path: from.clone(), load: FileLoad::Complete },
            start.clone(),
            None,
        );
        let buffer_id = buffer.id();
        let _handle = engine::insert(&buffers, buffer);

        let mut plugin = LspPlugin::default();
        let mut received = plugin.servers.connect(key("rust-analyzer"));
        plugin.capabilities.insert(
            key("rust-analyzer"),
            Capabilities { sync: Sync::Incremental, ..Capabilities::default() },
        );
        track(&mut plugin, buffer_id, from.to_str().expect("utf-8"), vec![key("rust-analyzer")]);
        plugin.sent.insert(from.clone(), Held { text: start.clone(), version: 0 });

        let at = Position { line: 0, character: 4 };
        let insert = TextEdit { range: Range { start: at, end: at }, new_text: "mut ".into() };
        let resolved = ResolvedEdit {
            edit: WorkspaceEdit {
                changes: vec![
                    Change::Edits { path: from.clone(), version: None, edits: vec![insert] },
                    Change::Rename { from, to, overwrite: false, ignore_if_exists: false },
                ],
            },
            origin: None,
            reply: None,
        };
        stage.handle_windowless(|ctx| plugin.put_edit(&resolved, ctx)).expect("made");
        let edits = heard::<BufferEdited>(&recorder);
        assert!(!edits.is_empty(), "the edit is announced");
        for edit in &edits {
            stage.read_only(|ctx| plugin.describe_edit(edit, ctx.buffers())).expect("describes");
        }

        let (mut server, mut opened_at, mut changed_at) = (None, None, None);
        for notice in notices(&mut received) {
            match notice {
                Notice::DidOpen { text, version, .. } => {
                    server = Some(text);
                    opened_at = Some(version);
                }
                Notice::DidChange { changes: Some(changes), version, .. } => {
                    replay(server.as_mut().expect("opened before it changed"), &changes);
                    changed_at = Some(version);
                }
                Notice::DidClose { .. } => {}
                other => panic!("unexpected {other:?}"),
            }
        }
        assert_eq!(server.expect("reopened").to_string(), "let mut count = 1;\n");
        assert!(opened_at < changed_at, "opened at {opened_at:?}, changed at {changed_at:?}");
    }

    #[test]
    fn a_renamed_file_is_repointed_and_reopened() {
        let recorder = Arc::new(Recorder::default());
        let mut stage = bare_stage(&recorder);
        let buffers = Arc::clone(stage.env().buffers());
        let buffer = Buffer::from_rope_with_source(
            BufferSource::File { path: PathBuf::from("/work/foo.rs"), load: FileLoad::Complete },
            Rope::from_str("fn main() {}\n"),
            None,
        );
        let buffer_id = buffer.id();
        let handle = engine::insert(&buffers, buffer);

        let mut plugin = LspPlugin::default();
        let mut received = plugin.servers.connect(key("rust-analyzer"));
        track(&mut plugin, buffer_id, "/work/foo.rs", vec![key("rust-analyzer")]);

        let moving = buffers.under(Path::new("/work/foo.rs"));
        stage.handle_windowless(|ctx| {
            plugin.reopen_renamed(Path::new("/work/bar.rs"), &moving, ctx)
        });

        let tracked = plugin.tracked.get(&buffer_id).expect("still tracked");
        assert_eq!(tracked.path, PathBuf::from("/work/bar.rs"));
        assert_eq!(tracked.uri, uri::from_path(Path::new("/work/bar.rs")));
        let buffer = buffers.get_from_handle(&handle);
        assert!(matches!(
            buffer.read().source(),
            BufferSource::File { path, .. } if path == Path::new("/work/bar.rs")
        ));
        assert_eq!(
            notices(&mut received),
            [
                Notice::DidClose { uri: uri::from_path(Path::new("/work/foo.rs")) },
                Notice::DidOpen {
                    uri: uri::from_path(Path::new("/work/bar.rs")),
                    language_id: "rust".into(),
                    version: 0,
                    text: "fn main() {}\n".into(),
                },
            ]
        );
    }

    #[test]
    fn a_renamed_directory_moves_every_buffer_inside_it() {
        let recorder = Arc::new(Recorder::default());
        let mut stage = bare_stage(&recorder);
        let buffers = Arc::clone(stage.env().buffers());
        let file = |path: &str| {
            engine::insert(
                &buffers,
                Buffer::from_rope_with_source(
                    BufferSource::File { path: PathBuf::from(path), load: FileLoad::Complete },
                    Rope::from_str("fn main() {}\n"),
                    None,
                ),
            )
        };
        let code = file("/work/src/main.rs");
        let notes = file("/work/src/docs/notes.txt");
        let beside = file("/work/srcs/other.rs");

        let mut plugin = LspPlugin::default();
        let mut received = plugin.servers.connect(key("rust-analyzer"));
        track(&mut plugin, code.id(), "/work/src/main.rs", vec![key("rust-analyzer")]);

        let moving = buffers.under(Path::new("/work/src"));
        stage.handle_windowless(|ctx| plugin.reopen_renamed(Path::new("/work/lib"), &moving, ctx));

        let path_of = |buffer_id| {
            let buffer = buffers.get(buffer_id).expect("open");
            buffer.read().source().path().expect("a file buffer").to_path_buf()
        };
        assert_eq!(path_of(code.id()), PathBuf::from("/work/lib/main.rs"));
        assert_eq!(path_of(notes.id()), PathBuf::from("/work/lib/docs/notes.txt"), "no server");
        assert_eq!(path_of(beside.id()), PathBuf::from("/work/srcs/other.rs"));
        assert_eq!(plugin.tracked[&code.id()].path, PathBuf::from("/work/lib/main.rs"));
        let uris: Vec<_> = notices(&mut received)
            .into_iter()
            .map(|notice| match notice {
                Notice::DidClose { uri } | Notice::DidOpen { uri, .. } => uri,
                other => panic!("not a close or open: {other:?}"),
            })
            .collect();
        assert_eq!(
            uris,
            [
                uri::from_path(Path::new("/work/src/main.rs")),
                uri::from_path(Path::new("/work/lib/main.rs")),
            ],
            "the tracked file closed and reopened"
        );
        assert_eq!(heard::<BufferRetargeted>(&recorder).len(), 2, "both moves are announced");
    }
}

#[cfg(test)]
mod sync_tests {
    use std::fs;

    use keydo_core::action::invocation::ActionInvocation;
    use keydo_core::buffer::core::Buffer;
    use keydo_core::buffer::save::SaveTarget;
    use keydo_core::catalog::Catalogs;
    use keydo_core::config::EditorConfig;
    use keydo_core::context::EngineEnv;
    use keydo_core::event::AnyEvent;
    use keydo_core::event::Event;
    use keydo_core::syntax::config::LanguageConfig;
    use keydo_core::test::engine;
    use keydo_core::test::engine::Plugged;
    use keydo_core::test::engine::Recorder;
    use keydo_core::test::engine::Stage;
    use keydo_core::transaction::Transaction;
    use serde_json::json;
    use tempfile::TempDir;
    use tokio::sync::mpsc::UnboundedReceiver;

    use super::*;
    use crate::diagnostic::Diagnostics;
    use crate::diagnostic::PublishedDiagnostics;
    use crate::extension::Reopen;
    use crate::servers::Outbound;

    /// A plugin serving Rust through one fake server, and a stage over a file of its own.
    pub(crate) struct Serving {
        pub(crate) plugged: Plugged<LspPlugin>,
        pub(crate) server: ServerKey,
        pub(crate) received: UnboundedReceiver<Outbound>,
        pub(crate) stage: Stage,
        path: PathBuf,
        recorder: Arc<Recorder>,
        _dir: TempDir,
    }

    impl Serving {
        pub(crate) fn new(text: &str) -> Self {
            Self::with_catalogs(text, |_| ())
        }

        /// The same, over catalogs `edit` has changed.
        pub(crate) fn with_catalogs(text: &str, edit: impl FnOnce(&mut Catalogs)) -> Self {
            let dir = tempfile::tempdir().expect("tempdir");
            let root = dir.path().canonicalize().expect("a canonical root");
            let path = root.join("main.rs");
            fs::write(&path, text).expect("write");
            let mut catalogs = Catalogs::new();
            catalogs.catalog_mut().set(ServerConfig::new("fake", "keydo-fake-server"));
            let rust = catalogs.catalog_mut::<LanguageConfig>().get_mut("rust").expect("bundled");
            rust.language_servers = vec!["fake".into()];
            edit(&mut catalogs);
            let mut env = engine::env_with_catalogs(EditorConfig::default(), catalogs);
            let mut plugged = Plugged::new(LspPlugin::default(), &mut env);
            let plugin = plugged.plugin();
            let server = ServerKey { name: "fake".into(), root: root.clone() };
            let received = plugin.servers.connect(server.clone());
            let buffer = Self::buffer(&env, &path);
            let recorder = Arc::new(Recorder::default());
            let stage = Stage::new(env, buffer, recorder.clone()).rooted_at(root);
            Self { plugged, server, received, stage, path, recorder, _dir: dir }
        }

        fn buffer(env: &EngineEnv, path: &Path) -> Buffer {
            let configured = env.live_config().load();
            Buffer::builder()
                .with_languages(configured.runtime.languages())
                .from_file(path.to_path_buf())
                .build()
                .expect("a buffer")
        }

        pub(crate) fn buffer_id(&self) -> BufferId {
            self.stage.buffer().id()
        }

        pub(crate) fn save_as(&mut self, name: &str) {
            let id = self.buffer_id();
            self.path = self.path.with_file_name(name);
            self.stage.handle_windowless(|ctx| {
                SaveTarget::prepare(ctx.buffers(), id, self.path.clone())
                    .unwrap()
                    .save(None, ctx)
                    .unwrap();
            });
            self.pump();
        }

        fn saved_file(&self) -> SavedFile {
            let buffer = self.stage.env().buffers().get_from_handle(self.stage.buffer());
            SavedFile::of(&buffer.read()).unwrap()
        }

        pub(crate) fn deliver<E: Event>(&mut self, payload: E::Payload) {
            self.stage.deliver::<E, _>(&mut self.plugged, payload);
        }

        /// Hands the plugin every event dispatched so far, and what those dispatch, in order.
        pub(crate) fn pump(&mut self) {
            for _ in 0..100 {
                let events = self.recorder.take();
                if events.is_empty() {
                    return;
                }
                for event in events {
                    self.stage.deliver_event(&mut self.plugged, event);
                }
            }
            panic!("the plugin's events still dispatch more after 100 rounds");
        }

        /// Makes `edits` with no window as author, then hands them over at once, as after a batch.
        fn edit(&mut self, edits: &[(usize, usize, &str)]) {
            let buffer = self.stage.env().buffers().get_from_handle(self.stage.buffer());
            for &(from, to, text) in edits {
                let mut buffer = buffer.write();
                let change =
                    Transaction::change(buffer.rope(), [(from, to, Some(text.into()))].into_iter());
                let epoch = buffer.history().mutation_epoch();
                let configured = self.stage.env().live_config().load();
                let loader = configured.runtime.languages();
                buffer.apply(change.changes(), epoch, loader).expect("the edit applies");
            }
            for edit in self.stage.edits() {
                self.deliver::<BufferEdited>(edit);
            }
        }

        fn text(&self) -> String {
            self.stage
                .env()
                .buffers()
                .get_from_handle(self.stage.buffer())
                .read()
                .rope()
                .to_string()
        }

        /// Every event dispatched since last asked, handed to nobody.
        pub(crate) fn events(&self) -> Vec<AnyEvent> {
            self.recorder.take()
        }

        /// The actions dispatched to the window since last asked.
        pub(crate) fn actions(&self) -> Vec<ActionInvocation> {
            self.recorder.take_actions()
        }

        /// What the user has been told since last asked.
        fn told(&self) -> Vec<String> {
            let told = self.recorder.take_events::<UserNotification>();
            told.into_iter().map(|notification| notification.message).collect()
        }

        fn notices(&mut self) -> Vec<Notice> {
            tests::notices(&mut self.received)
        }
    }

    #[tokio::test]
    async fn saving_as_closes_the_hover_and_discards_a_late_answer() {
        let mut serving = Serving::new("fn main() {}\n");
        serving.deliver::<BufferOpened>(serving.buffer_id());
        serving.deliver::<WindowOpened>(());
        let plugin = serving.plugged.plugin();
        let caps = Capabilities { hover: true, ..Capabilities::default() };
        plugin.capabilities.insert(serving.server.clone(), caps);
        serving.stage.handle(|ctx| plugin.hover(&(), ctx)).unwrap();
        let Some(Outbound::Request { reply, .. }) = tests::sent(&mut serving.received).pop() else {
            panic!("a hover request");
        };
        let id = serving.stage.buffer().id();
        serving.stage.handle(|ctx| {
            let anchor = ctx.focused_widget().typed().unwrap();
            plugin.show_hover(anchor, "previous".into(), (id, 0), ctx);
        });
        let visible = |stage: &Stage| {
            stage.read_only(|ctx| ctx.read_all::<hover::panel::HoverPanel>().next().is_some())
        };
        assert!(visible(&serving.stage));

        serving.save_as("other.rs");
        assert!(!visible(&serving.stage));
        reply(Ok(json!({ "contents": "late" })));
        serving.pump();
        assert!(!visible(&serving.stage));
    }

    #[tokio::test]
    async fn opening_a_file_tells_its_server_what_the_buffer_holds() {
        let mut serving = Serving::new("fn main() {}\n");

        serving.deliver::<BufferOpened>(serving.buffer_id());

        let notices = serving.notices();
        let [Notice::DidOpen { uri, language_id, text, .. }] = notices.as_slice() else {
            panic!("one didOpen");
        };
        assert_eq!(*uri, uri::from_path(&serving.path));
        assert_eq!(language_id, "rust");
        assert_eq!(text.to_string(), "fn main() {}\n");
    }

    #[tokio::test]
    async fn a_language_is_announced_by_its_protocol_id_and_served_by_its_name() {
        let mut serving = Serving::with_catalogs("fn main() {}\n", |catalogs| {
            let rust = catalogs.catalog_mut::<LanguageConfig>().get_mut("rust").expect("bundled");
            rust.language_id = Some("rustreact".into());
        });
        let buffer_id = serving.buffer_id();
        serving.deliver::<BufferOpened>(buffer_id);

        let reopen = Reopen { server: "fake".into(), buffer_ids: vec![buffer_id] };
        let plugin = serving.plugged.plugin();
        serving.stage.handle(|ctx| plugin.reopen_documents(&reopen, ctx)).expect("reopened");
        let renamed = serving.path.with_file_name("renamed.rs");
        let moving = serving.stage.env().buffers().under(&serving.path);
        serving.stage.handle_windowless(|ctx| plugin.reopen_renamed(&renamed, &moving, ctx));

        let announced: Vec<_> = serving
            .notices()
            .into_iter()
            .filter_map(|notice| match notice {
                Notice::DidOpen { language_id, .. } => Some(language_id),
                _ => None,
            })
            .collect();
        assert_eq!(announced, ["rustreact"; 3], "opened, reopened and renamed");
    }

    /// A Rust file whose language names `servers`, none of which is installed.
    fn serving_with(servers: &[&str]) -> Serving {
        Serving::with_catalogs("fn main() {}\n", |catalogs| {
            for name in ["absent", "missing"] {
                let command = format!("keydo-no-such-{name}");
                catalogs.catalog_mut().set(ServerConfig::new(name, command));
            }
            let rust = catalogs.catalog_mut::<LanguageConfig>().get_mut("rust").expect("bundled");
            rust.language_servers = servers.iter().map(ToString::to_string).collect();
        })
    }

    #[tokio::test]
    async fn servers_that_are_not_installed_are_named_only_when_something_is_asked() {
        let mut serving = serving_with(&["absent", "missing"]);
        let buffer_id = serving.buffer_id();

        serving.deliver::<BufferOpened>(buffer_id);
        serving.edit(&[(0, 0, "// top\n")]);
        serving.deliver::<BufferSaved>(serving.saved_file());
        assert_eq!(serving.told(), Vec::<String>::new());

        let plugin = serving.plugged.plugin();
        assert!(!plugin.tracked.contains_key(&buffer_id));
        serving
            .stage
            .handle(|ctx| plugin.goto::<gen_lsp_types::DefinitionRequest>(&(), ctx))
            .expect("handled");
        serving.stage.handle(|ctx| plugin.open_workspace_symbols(&(), ctx)).expect("handled");
        let named = "This file's language servers are not installed: \
                     absent (`keydo-no-such-absent`), missing (`keydo-no-such-missing`)";
        assert_eq!(serving.told(), [named, named]);

        serving.deliver::<BufferClosed>(buffer_id);
        assert!(serving.plugged.plugin().not_installed.is_empty());
    }

    #[tokio::test]
    async fn a_save_as_cleanup_reaches_the_servers_once() {
        let mut serving = Serving::new("a \nb");
        let root = serving.path.parent().expect("a root").to_path_buf();
        fs::write(
            root.join(".editorconfig"),
            "root = true\n[*]\ntrim_trailing_whitespace = true\ninsert_final_newline = true\n",
        )
        .expect("write");
        serving.deliver::<BufferOpened>(serving.buffer_id());

        serving.save_as("other.rs");

        assert_eq!(serving.text(), "a\nb\n");
        let held = Rope::from(serving.text());
        assert!(serving.plugged.plugin().servers_hold(&serving.path, &held));
    }

    #[tokio::test]
    async fn saving_as_plain_text_clears_missing_servers_for_the_previous_language() {
        let mut serving = serving_with(&["absent"]);
        let id = serving.buffer_id();
        serving.deliver::<BufferOpened>(id);
        assert!(serving.plugged.plugin().not_installed.contains_key(&id));
        serving.save_as("notes.txt");
        assert!(!serving.plugged.plugin().not_installed.contains_key(&id));
    }

    #[tokio::test]
    async fn the_installed_servers_of_a_language_run_without_the_rest() {
        let mut serving = serving_with(&["absent", "fake", "missing"]);
        let buffer_id = serving.buffer_id();

        serving.deliver::<BufferOpened>(buffer_id);

        assert_eq!(serving.notices().len(), 1, "opened on the one that runs");
        assert_eq!(serving.told(), Vec::<String>::new());
        let plugin = serving.plugged.plugin();
        assert_eq!(plugin.tracked[&buffer_id].servers, [serving.server.clone()]);
        assert!(plugin.not_installed.is_empty());
    }

    #[tokio::test]
    async fn a_server_that_is_there_and_cannot_start_is_reported() {
        let dir = tempfile::tempdir().expect("tempdir");
        let command = dir.path().join("not-executable");
        fs::write(&command, "").expect("write");
        let mut serving = Serving::with_catalogs("fn main() {}\n", |catalogs| {
            let command = command.to_str().expect("utf-8");
            catalogs.catalog_mut().set(ServerConfig::new("broken", command));
            let rust = catalogs.catalog_mut::<LanguageConfig>().get_mut("rust").expect("bundled");
            rust.language_servers = vec!["broken".into()];
        });

        serving.deliver::<BufferOpened>(serving.buffer_id());

        let told = serving.told();
        let [message] = told.as_slice() else { panic!("told once: {told:?}") };
        assert!(message.starts_with("Could not start broken: The command `"), "{message}");
        assert!(message.contains("not-executable"), "{message}");
    }

    #[tokio::test]
    async fn a_second_buffer_on_a_file_the_server_holds_is_tracked_and_not_announced_again() {
        let mut serving = Serving::new("fn main() {}\n");
        serving.deliver::<BufferOpened>(serving.buffer_id());
        let _opened = serving.notices();

        let second = Serving::buffer(serving.stage.env(), &serving.path);
        let second = engine::insert(serving.stage.env().buffers(), second).id();
        serving.deliver::<BufferOpened>(second);

        assert_eq!(serving.notices(), []);
        assert!(
            serving.plugged.plugin().tracked.contains_key(&second),
            "it is followed all the same"
        );
    }

    #[tokio::test]
    async fn edits_bring_a_server_taking_edits_to_what_the_buffer_holds() {
        let mut serving = Serving::new("fn main() {\n    let a = 1;\n}\n");
        let caps = Capabilities { sync: Sync::Incremental, ..Capabilities::default() };
        serving.plugged.plugin().capabilities.insert(serving.server.clone(), caps);
        serving.deliver::<BufferOpened>(serving.buffer_id());
        let notices = serving.notices();
        let [Notice::DidOpen { text, version: opened, .. }] = notices.as_slice() else {
            panic!("one didOpen");
        };
        let (mut server, mut version) = (text.clone(), *opened);

        serving.edit(&[(0, 0, "// top\n"), (20, 30, "let b = 22"), (5, 22, "")]);

        let changed = serving.notices();
        assert_eq!(changed.len(), 3, "one change per edit");
        for notice in changed {
            let Notice::DidChange { changes: Some(changes), version: changed, .. } = notice else {
                panic!("a server taking edits is sent edits");
            };
            assert!(changed > version, "each edit is a newer version");
            version = changed;
            tests::replay(&mut server, &changes);
        }
        assert_eq!(server.to_string(), serving.text());
    }

    #[tokio::test]
    async fn saving_a_file_tells_its_server() {
        let mut serving = Serving::new("fn main() {}\n");
        serving.deliver::<BufferOpened>(serving.buffer_id());
        let _opened = serving.notices();

        serving.deliver::<BufferSaved>(serving.saved_file());

        assert_eq!(serving.notices(), [Notice::DidSave { uri: uri::from_path(&serving.path) }]);
    }

    #[tokio::test]
    async fn saving_under_a_new_path_moves_the_document_without_restarting_its_server() {
        let mut serving = Serving::new("fn main() {}\n");
        let id = serving.buffer_id();
        serving.deliver::<BufferOpened>(id);
        let _opened = serving.notices();
        let buffer = serving.stage.env().buffers().get(id).unwrap();
        buffer.write().marks_mut().get_mut::<Diagnostics>();
        let path = serving.path.with_file_name("new.rs");
        let previous = serving.saved_file();
        fs::copy(&serving.path, &path).unwrap();
        engine::retarget(serving.stage.env().buffers(), &[(id, path.clone())]);
        serving.deliver::<BufferSaved>(previous.clone());
        assert!(serving.notices().is_empty());
        serving.deliver::<BufferSaved>(serving.saved_file());
        serving.deliver::<BufferSaved>(previous);

        let notices = serving.notices();
        let [
            Notice::DidClose { uri: old },
            Notice::DidOpen { uri, text, .. },
            Notice::DidSave { uri: saved },
        ] = notices.as_slice()
        else {
            panic!("expected close, open and save, got {notices:?}");
        };
        assert_eq!(old, &uri::from_path(&serving.path));
        assert_eq!(uri, &uri::from_path(&path));
        assert_eq!(saved, uri);
        assert_eq!(text.to_string(), serving.text());
        assert!(!serving.plugged.plugin().sent.contains_key(&serving.path));
        assert!(buffer.read().marks().get::<Diagnostics>().is_none());
        serving.edit(&[(0, 0, "// edit\n")]);
        assert!(matches!(serving.notices().as_slice(),
            [Notice::DidChange { uri: edited, .. }] if edited == uri));
    }

    #[tokio::test]
    async fn a_first_save_attaches_an_untracked_buffer_to_its_language_server() {
        let mut serving = Serving::new("fn main() {}\n");
        serving.deliver::<BufferSaved>(serving.saved_file());
        assert!(matches!(serving.notices().as_slice(),
            [Notice::DidOpen { uri, .. }, Notice::DidSave { uri: saved }]
                if *uri == uri::from_path(&serving.path) && uri == saved));
    }

    #[tokio::test]
    async fn a_diagnostic_keeps_to_its_text_when_text_goes_in_against_either_end() {
        let mut serving = Serving::new("fn main() {\n    bad();\n}\n");
        serving.deliver::<BufferOpened>(serving.buffer_id());
        let reported = serde_json::from_value(json!({
            "range": {
                "start": { "line": 1, "character": 4 },
                "end": { "line": 1, "character": 7 },
            },
            "message": "cannot find function `bad`",
        }));
        let published = PublishedDiagnostics {
            server: serving.server.clone(),
            path: serving.path.clone(),
            diagnostics: vec![reported.expect("a diagnostic")],
            version: None,
        };
        serving.deliver::<DiagnosticsPublished>(published);

        serving.edit(&[(0, 0, "// top\n"), (23, 23, "x"), (27, 27, "y")]);

        assert!(serving.text().contains("xbady"), "both went in against it");
        let buffer = serving.stage.env().buffers().get_from_handle(serving.stage.buffer());
        let buffer = buffer.read();
        let marks = buffer.marks().get::<Diagnostics>().expect("diagnostic marks");
        let [mark] = marks.iter().collect::<Vec<_>>()[..] else { panic!("one diagnostic") };
        assert!(mark.is_valid());
        assert_eq!(buffer.rope().slice(mark.range.start..mark.range.end).to_string(), "bad");
    }
}

#[cfg(test)]
mod ask_tests {
    use gen_lsp_types::DefinitionRequest;
    use gen_lsp_types::HoverRequest;
    use gen_lsp_types::TypeDefinitionRequest;
    use keydo_core::dispatch::DispatchMessage;
    use keydo_core::dispatch::DispatchSink;
    use keydo_core::test::engine::Recorder;
    use keydo_core::transaction::Transaction;
    use serde_json::json;
    use tokio::sync::mpsc::UnboundedReceiver;

    use super::tests::bare_stage;
    use super::tests::definition_question;
    use super::tests::heard;
    use super::tests::hover_question;
    use super::tests::key;
    use super::tests::sent;
    use super::tests::signature_question;
    use super::tests::track;
    use super::*;
    use crate::apply::Origin;
    use crate::completion::Question;
    use crate::completion::trigger_of;
    use crate::servers::Outbound;

    const WINDOW: WindowId = WindowId::new(1);
    const OTHER_WINDOW: WindowId = WindowId::new(10);
    const THIRD_WINDOW: WindowId = WindowId::new(11);
    const BUFFER: BufferId = BufferId::new(1);
    const OTHER_BUFFER: BufferId = BufferId::new(2);

    struct Silent;

    impl DispatchSink for Silent {
        fn dispatch(&self, _message: DispatchMessage) {}
    }

    fn silent() -> DispatchBus {
        DispatchBus::new(Arc::new(Silent))
    }

    /// What one server was sent; reading the channel empties it, so both come out of one drain.
    fn traffic(received: &mut UnboundedReceiver<Outbound>) -> Traffic {
        let mut traffic = Traffic::default();
        for outbound in sent(received) {
            match outbound {
                Outbound::Request { id, reply, .. } => {
                    traffic.asked.push(id);
                    traffic.replies.push(reply);
                }
                Outbound::Cancel { id } => traffic.cancelled.push(id),
                _ => {}
            }
        }
        traffic
    }

    #[derive(Default)]
    struct Traffic {
        /// The ids this server was asked under, in order.
        asked: Vec<i64>,
        /// The ids this server was told to forget, in order.
        cancelled: Vec<i64>,
        /// What answers each of `asked`.
        replies: Vec<OnAnswer>,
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

    /// What the user is shown when a question to one server is answered with `failure`.
    fn shown_for(failure: RequestFailed) -> Vec<String> {
        let server = key("pyright");
        let mut plugin = LspPlugin::default();
        let mut to_server = plugin.servers.connect(server.clone());
        signing(&mut plugin, &server, &[]);
        track(&mut plugin, BUFFER, "/work/a.py", vec![server.clone()]);
        let shown = Arc::new(Shown::default());
        let dispatch = DispatchBus::new(shown.clone());
        plugin
            .ask_one::<SignatureHelpRequest>(
                &dispatch,
                WINDOW,
                BUFFER,
                &server,
                signature_question(),
                |_| Box::new(|_| ()),
            )
            .expect("asked");
        let Some(Outbound::Request { reply, .. }) = sent(&mut to_server).pop() else {
            panic!("the question went to the server");
        };
        reply(Err(failure));
        shown.0.lock().expect("not poisoned").clone()
    }

    #[test]
    fn a_request_the_server_took_down_with_it_is_not_reported_on_its_own() {
        assert_eq!(
            shown_for(RequestFailed::Disconnected { method: "textDocument/signatureHelp".into() }),
            Vec::<String>::new(),
            "the session's end already says the server disconnected"
        );
    }

    #[test]
    fn a_request_the_server_refused_is_reported() {
        let failure = RequestFailed::Server {
            method: "textDocument/signatureHelp".into(),
            code: -32603,
            message: "internal error".into(),
        };
        assert_eq!(
            shown_for(failure),
            ["Could not complete textDocument/signatureHelp: internal error"]
        );
    }

    /// Asks rust-analyzer what the call in `buffer_id` takes, on behalf of window 1.
    fn ask_signature(plugin: &mut LspPlugin, buffer_id: BufferId) -> anyhow::Result<()> {
        ask_signature_from(plugin, WINDOW, buffer_id)
    }

    /// Asks on behalf of one window, which is what decides whose answer is superseded.
    fn ask_signature_from(
        plugin: &mut LspPlugin,
        window_id: WindowId,
        buffer_id: BufferId,
    ) -> anyhow::Result<()> {
        plugin.ask_one::<SignatureHelpRequest>(
            &silent(),
            window_id,
            buffer_id,
            &key("rust-analyzer"),
            signature_question(),
            |_| Box::new(|_| ()),
        )
    }

    #[test]
    fn only_the_outstanding_question_is_answered_and_only_once() {
        let server = key("rust-analyzer");
        let mut plugin = LspPlugin::default();
        let mut to_server = plugin.servers.connect(server.clone());
        signing(&mut plugin, &server, &[]);
        track(&mut plugin, BUFFER, "/work/a.rs", vec![server]);
        ask_signature(&mut plugin, BUFFER).expect("asked");
        ask_signature(&mut plugin, BUFFER).expect("asked again");
        let asked = traffic(&mut to_server).asked;

        assert!(!plugin.take_answer(WINDOW, Feature::SignatureHelp, asked[0]), "superseded");
        assert!(plugin.take_answer(WINDOW, Feature::SignatureHelp, asked[1]));
        assert!(!plugin.take_answer(WINDOW, Feature::SignatureHelp, asked[1]), "already answered");
    }

    #[test]
    fn only_the_server_named_is_asked_when_two_offer_it() {
        let (first, second) = (key("pyright"), key("rust-analyzer"));
        let mut plugin = LspPlugin::default();
        let mut to_first = plugin.servers.connect(first.clone());
        let mut to_second = plugin.servers.connect(second.clone());
        signing(&mut plugin, &first, &[]);
        signing(&mut plugin, &second, &[]);
        track(&mut plugin, BUFFER, "/work/a.py", vec![first, second]);

        ask_signature(&mut plugin, BUFFER).expect("the second one shows signatures");

        assert!(traffic(&mut to_first).asked.is_empty(), "listed first, but not the one named");
        assert_eq!(traffic(&mut to_second).asked.len(), 1);
    }

    #[test]
    fn asking_again_takes_back_the_question_it_replaces() {
        let attached = key("rust-analyzer");
        let mut plugin = LspPlugin::default();
        let mut received = plugin.servers.connect(attached.clone());
        signing(&mut plugin, &attached, &[]);
        track(&mut plugin, BUFFER, "/work/a.rs", vec![attached]);

        ask_signature(&mut plugin, BUFFER).expect("asked");
        let first = traffic(&mut received).asked;
        assert_eq!(first.len(), 1);

        ask_signature(&mut plugin, BUFFER).expect("asked again");
        assert_eq!(
            traffic(&mut received).cancelled,
            first,
            "the answer to the first is no longer wanted"
        );
    }

    #[test]
    fn the_first_question_is_not_taken_back() {
        let attached = key("rust-analyzer");
        let mut plugin = LspPlugin::default();
        let mut received = plugin.servers.connect(attached.clone());
        signing(&mut plugin, &attached, &[]);
        track(&mut plugin, BUFFER, "/work/a.rs", vec![attached]);

        ask_signature(&mut plugin, BUFFER).expect("asked");

        assert!(traffic(&mut received).cancelled.is_empty(), "nothing was in flight to take back");
    }

    #[test]
    fn one_pane_asking_does_not_take_back_another_pane_s_question() {
        let attached = key("rust-analyzer");
        let mut plugin = LspPlugin::default();
        let mut received = plugin.servers.connect(attached.clone());
        signing(&mut plugin, &attached, &[]);
        track(&mut plugin, BUFFER, "/work/a.rs", vec![attached.clone()]);
        track(&mut plugin, OTHER_BUFFER, "/work/b.rs", vec![attached]);

        ask_signature_from(&mut plugin, OTHER_WINDOW, BUFFER).expect("the first pane asks");
        ask_signature_from(&mut plugin, THIRD_WINDOW, OTHER_BUFFER).expect("the second pane asks");

        let traffic = traffic(&mut received);
        assert_eq!(traffic.asked.len(), 2, "both panes are waiting on an answer");
        assert!(
            traffic.cancelled.is_empty(),
            "the second pane's question is not the first pane's question"
        );
    }

    #[test]
    fn a_closing_window_takes_back_what_it_was_waiting_on() {
        let attached = key("rust-analyzer");
        let mut plugin = LspPlugin::default();
        let mut received = plugin.servers.connect(attached.clone());
        signing(&mut plugin, &attached, &[]);
        track(&mut plugin, BUFFER, "/work/a.rs", vec![attached.clone()]);
        track(&mut plugin, OTHER_BUFFER, "/work/b.rs", vec![attached]);

        ask_signature_from(&mut plugin, OTHER_WINDOW, BUFFER).expect("the first pane asks");
        ask_signature_from(&mut plugin, THIRD_WINDOW, OTHER_BUFFER).expect("the second pane asks");
        let ids = traffic(&mut received).asked;

        plugin.on_window_closed(&OTHER_WINDOW).expect("closes");

        assert_eq!(traffic(&mut received).cancelled, ids[..1], "only the closed pane's question");
        assert_eq!(plugin.in_flight.len(), 1, "the open pane is still waiting");
    }

    #[test]
    fn nothing_is_asked_about_a_file_no_server_watches() {
        let mut plugin = LspPlugin::default();

        let Err(refused) = ask_signature(&mut plugin, BUFFER) else {
            panic!("nobody is watching it")
        };

        assert!(
            refused.to_string().contains("No language server is watching this file"),
            "said instead: {refused}"
        );
    }

    #[test]
    fn a_feature_nobody_offers_names_the_feature() {
        let attached = key("rust-analyzer");
        let mut plugin = LspPlugin::default();
        let mut received = plugin.servers.connect(attached.clone());
        plugin.capabilities.insert(attached.clone(), Capabilities::default());
        track(&mut plugin, BUFFER, "/work/a.rs", vec![attached]);

        let Err(refused) = ask_signature(&mut plugin, BUFFER) else {
            panic!("it cannot show signatures")
        };

        assert!(refused.to_string().contains("signature help"), "said instead: {refused}");
        assert!(traffic(&mut received).asked.is_empty(), "and it was not asked anyway");
    }

    /// Says `server` can hover.
    fn hovering(plugin: &mut LspPlugin, server: &ServerKey) {
        plugin
            .capabilities
            .insert(server.clone(), Capabilities { hover: true, ..Capabilities::default() });
    }

    /// Two connected servers on buffer 1 that both hover.
    fn two_hovering() -> (LspPlugin, UnboundedReceiver<Outbound>, UnboundedReceiver<Outbound>) {
        let (first, second) = (key("pyright"), key("ruff"));
        let mut plugin = LspPlugin::default();
        let to_first = plugin.servers.connect(first.clone());
        let to_second = plugin.servers.connect(second.clone());
        hovering(&mut plugin, &first);
        hovering(&mut plugin, &second);
        track(&mut plugin, BUFFER, "/work/a.py", vec![first, second]);
        (plugin, to_first, to_second)
    }

    /// Asks every server of buffer 1 to hover on behalf of window 1, as the action does.
    fn gather_hover(plugin: &mut LspPlugin) -> Delivered<Option<String>> {
        let delivered = Delivered::default();
        let into = Arc::clone(&delivered);
        plugin
            .ask_all::<HoverRequest, _>(
                WINDOW,
                BUFFER,
                hover_question(),
                |_, result| hover::contents_of(result),
                move |gathered| into.lock().expect("not poisoned").push(gathered),
            )
            .expect("asked");
        delivered
    }

    fn prose(text: &str) -> Value {
        json!({ "contents": text })
    }

    #[test]
    fn every_server_that_hovers_is_asked() {
        let (mut plugin, mut to_first, mut to_second) = two_hovering();

        gather_hover(&mut plugin);

        assert_eq!(traffic(&mut to_first).asked.len(), 1);
        assert_eq!(traffic(&mut to_second).asked.len(), 1);
    }

    #[test]
    fn the_first_server_with_something_to_say_is_shown_even_when_it_answers_second() {
        let (mut plugin, mut to_first, mut to_second) = two_hovering();
        let delivered = gather_hover(&mut plugin);

        reply_of(&mut to_second)(Ok(prose("from ruff")));
        reply_of(&mut to_first)(Ok(prose("from pyright")));

        let gathered = only(&delivered);
        assert_eq!(hover::first_with_content(&gathered.answers), Some("from pyright"));
    }

    #[test]
    fn a_hovering_server_with_nothing_to_say_is_passed_over_for_the_next() {
        let (mut plugin, mut to_first, mut to_second) = two_hovering();
        let delivered = gather_hover(&mut plugin);

        reply_of(&mut to_first)(Ok(prose("  \n")));
        reply_of(&mut to_second)(Ok(prose("from ruff")));

        let gathered = only(&delivered);
        assert_eq!(hover::first_with_content(&gathered.answers), Some("from ruff"));
    }

    #[test]
    fn a_hover_nobody_had_anything_for_shows_and_says_nothing() {
        let (mut plugin, mut to_first, mut to_second) = two_hovering();
        let delivered = gather_hover(&mut plugin);

        reply_of(&mut to_first)(Ok(Value::Null));
        reply_of(&mut to_second)(Ok(prose("")));

        let gathered = only(&delivered);
        assert_eq!(hover::first_with_content(&gathered.answers), None);
        assert!(gathered.why_unanswered().is_none(), "hovering over nothing is not an error");
    }

    #[test]
    fn a_hover_nobody_had_anything_for_reports_a_server_that_refused() {
        let (mut plugin, mut to_first, mut to_second) = two_hovering();
        let delivered = gather_hover(&mut plugin);

        reply_of(&mut to_first)(Ok(Value::Null));
        reply_of(&mut to_second)(Err(RequestFailed::Server {
            method: "textDocument/hover".into(),
            code: -32603,
            message: "internal error".into(),
        }));

        let gathered = only(&delivered);
        assert_eq!(hover::first_with_content(&gathered.answers), None);
        let said = gathered.why_unanswered().expect("something is said");
        assert_eq!(said.message, "Could not complete textDocument/hover: internal error");
    }

    #[test]
    fn hovering_again_drops_the_answers_to_the_hover_it_replaces() {
        let (mut plugin, mut to_first, mut to_second) = two_hovering();
        let superseded = gather_hover(&mut plugin);
        let mut old_first = traffic(&mut to_first);
        let mut old_second = traffic(&mut to_second);

        let _current = gather_hover(&mut plugin);

        assert_eq!(traffic(&mut to_first).cancelled, old_first.asked);
        assert_eq!(traffic(&mut to_second).cancelled, old_second.asked);
        old_first.replies.remove(0)(Ok(prose("already on its way")));
        old_second.replies.remove(0)(Err(RequestFailed::Cancelled));
        assert!(!plugin.take_gathered(Feature::Hover, WINDOW, only(&superseded).id));
    }

    /// Says `server` can find definitions.
    fn defining(plugin: &mut LspPlugin, server: &ServerKey) {
        plugin
            .capabilities
            .insert(server.clone(), Capabilities { definition: true, ..Capabilities::default() });
    }

    /// Every finished gather, as delivered.
    type Delivered<T = Value> = Arc<std::sync::Mutex<Vec<Gathered<T>>>>;

    /// Asks every server of buffer 1 for a definition on behalf of `window_id`, keeping each
    /// server's answer as it came.
    fn gather_definition(plugin: &mut LspPlugin, window_id: WindowId) -> Delivered {
        let delivered = Delivered::default();
        let into = Arc::clone(&delivered);
        plugin
            .ask_all::<DefinitionRequest, _>(
                window_id,
                BUFFER,
                definition_question(),
                |_, result| result,
                move |gathered| into.lock().expect("not poisoned").push(gathered),
            )
            .expect("asked");
        delivered
    }

    /// The one gather delivered so far.
    fn only<T>(delivered: &Delivered<T>) -> Gathered<T> {
        let mut delivered = delivered.lock().expect("not poisoned");
        assert_eq!(delivered.len(), 1, "one gather finished");
        delivered.pop().expect("one")
    }

    /// The reply to the one request a server was sent.
    fn reply_of(received: &mut UnboundedReceiver<Outbound>) -> OnAnswer {
        let mut replies = traffic(received).replies;
        assert_eq!(replies.len(), 1, "asked once");
        replies.remove(0)
    }

    fn refused() -> RequestFailed {
        RequestFailed::Server {
            method: "textDocument/definition".into(),
            code: -32603,
            message: "internal error".into(),
        }
    }

    /// Two connected servers on buffer 1 that both find definitions.
    fn two_defining() -> (LspPlugin, UnboundedReceiver<Outbound>, UnboundedReceiver<Outbound>) {
        let (first, second) = (key("pyright"), key("ruff"));
        let mut plugin = LspPlugin::default();
        let to_first = plugin.servers.connect(first.clone());
        let to_second = plugin.servers.connect(second.clone());
        defining(&mut plugin, &first);
        defining(&mut plugin, &second);
        track(&mut plugin, BUFFER, "/work/a.py", vec![first, second]);
        (plugin, to_first, to_second)
    }

    #[test]
    fn every_server_that_finds_definitions_is_asked() {
        let (mut plugin, mut to_first, mut to_second) = two_defining();

        gather_definition(&mut plugin, WINDOW);

        assert_eq!(traffic(&mut to_first).asked.len(), 1);
        assert_eq!(traffic(&mut to_second).asked.len(), 1);
    }

    #[test]
    fn answers_come_in_configured_order_whichever_arrives_first() {
        let (mut plugin, mut to_first, mut to_second) = two_defining();
        let delivered = gather_definition(&mut plugin, WINDOW);

        reply_of(&mut to_second)(Ok(json!("second")));
        assert!(delivered.lock().expect("not poisoned").is_empty(), "the first is still out");
        reply_of(&mut to_first)(Ok(json!("first")));

        let gathered = only(&delivered);
        assert_eq!(
            gathered.answers,
            [(key("pyright"), json!("first")), (key("ruff"), json!("second"))]
        );
        assert!(gathered.failures.is_empty());
    }

    #[test]
    fn one_server_failing_still_delivers_the_other() {
        let (mut plugin, mut to_first, mut to_second) = two_defining();
        let delivered = gather_definition(&mut plugin, WINDOW);

        reply_of(&mut to_first)(Err(refused()));
        reply_of(&mut to_second)(Ok(json!("second")));

        let gathered = only(&delivered);
        assert_eq!(gathered.answers, [(key("ruff"), json!("second"))]);
        assert_eq!(gathered.failures.len(), 1);
        assert_eq!(gathered.failures[0].0, key("pyright"));
    }

    #[test]
    fn a_server_that_has_already_gone_does_not_end_the_gather_early() {
        let (gone, second) = (key("pyright"), key("ruff"));
        let mut plugin = LspPlugin::default();
        let mut to_second = plugin.servers.connect(second.clone());
        defining(&mut plugin, &gone);
        defining(&mut plugin, &second);
        track(&mut plugin, BUFFER, "/work/a.py", vec![gone.clone(), second]);

        let delivered = gather_definition(&mut plugin, WINDOW);
        assert!(
            delivered.lock().expect("not poisoned").is_empty(),
            "the gone server replied while it was asked, and the other is still out"
        );
        reply_of(&mut to_second)(Ok(json!("second")));

        let gathered = only(&delivered);
        assert_eq!(gathered.answers, [(key("ruff"), json!("second"))]);
        assert!(matches!(gathered.failures[..], [(ref server, RequestFailed::Disconnected { .. })]
            if *server == gone));
    }

    #[test]
    fn nothing_found_with_a_failure_reports_the_failure() {
        let (mut plugin, mut to_first, mut to_second) = two_defining();
        let delivered = gather_definition(&mut plugin, WINDOW);

        reply_of(&mut to_first)(Ok(Value::Null));
        reply_of(&mut to_second)(Err(refused()));

        let said = only(&delivered).why_empty("No definition found").expect("something is said");
        assert_eq!(said.message, "Could not complete textDocument/definition: internal error");
    }

    #[test]
    fn nothing_found_by_every_server_says_so() {
        let (mut plugin, mut to_first, mut to_second) = two_defining();
        let delivered = gather_definition(&mut plugin, WINDOW);

        reply_of(&mut to_first)(Ok(Value::Null));
        reply_of(&mut to_second)(Ok(Value::Null));

        let said = only(&delivered).why_empty("No definition found").expect("something is said");
        assert_eq!(said.message, "No definition found");
    }

    #[test]
    fn nothing_found_while_a_server_is_still_starting_says_so() {
        // Named for this test alone: server states are shared by every test.
        let (starting, second) = (key("gather-still-starting"), key("ruff"));
        status::server_states().set(
            starting.clone(),
            status::SessionId(0),
            status::State::Starting,
        );
        let mut plugin = LspPlugin::default();
        let mut to_second = plugin.servers.connect(second.clone());
        defining(&mut plugin, &second);
        track(&mut plugin, BUFFER, "/work/a.py", vec![starting.clone(), second]);

        let delivered = gather_definition(&mut plugin, WINDOW);
        reply_of(&mut to_second)(Ok(Value::Null));
        status::server_states().remove(&starting, status::SessionId(0));

        let said = only(&delivered).why_empty("No definition found").expect("something is said");
        assert_eq!(said.message, "gather-still-starting is still starting");
    }

    #[test]
    fn asking_again_takes_back_every_server_s_question_and_drops_the_old_answers() {
        let (mut plugin, mut to_first, mut to_second) = two_defining();
        let superseded = gather_definition(&mut plugin, WINDOW);
        let mut old_first = traffic(&mut to_first);
        let mut old_second = traffic(&mut to_second);

        let current = gather_definition(&mut plugin, WINDOW);

        let mut new_first = traffic(&mut to_first);
        let mut new_second = traffic(&mut to_second);
        assert_eq!(new_first.cancelled, old_first.asked);
        assert_eq!(new_second.cancelled, old_second.asked);
        old_first.replies.remove(0)(Err(RequestFailed::Cancelled));
        old_second.replies.remove(0)(Ok(json!("already on its way")));
        let superseded = only(&superseded);
        assert!(!plugin.take_gathered(Feature::Definition, WINDOW, superseded.id), "superseded");

        new_first.replies.remove(0)(Ok(Value::Null));
        new_second.replies.remove(0)(Ok(Value::Null));
        let current = only(&current);
        assert!(plugin.take_gathered(Feature::Definition, WINDOW, current.id));
        assert!(!plugin.take_gathered(Feature::Definition, WINDOW, current.id), "already answered");
    }

    #[test]
    fn asking_for_a_type_takes_back_the_question_about_the_definition() {
        let server = key("pyright");
        let recorder = Arc::new(Recorder::default());
        let mut stage = bare_stage(&recorder);
        let shown = stage.buffer().id();
        let mut plugin = LspPlugin::default();
        let mut to_server = plugin.servers.connect(server.clone());
        let offered =
            Capabilities { definition: true, type_definition: true, ..Capabilities::default() };
        plugin.capabilities.insert(server.clone(), offered);
        track(&mut plugin, shown, "/work/a.py", vec![server]);

        stage.handle(|ctx| plugin.goto::<DefinitionRequest>(&(), ctx)).expect("asked");
        let mut definition = traffic(&mut to_server);
        stage.handle(|ctx| plugin.goto::<TypeDefinitionRequest>(&(), ctx)).expect("asked");
        let mut of_type = traffic(&mut to_server);

        assert_eq!(of_type.cancelled, definition.asked);
        definition.replies.remove(0)(Ok(Value::Null));
        of_type.replies.remove(0)(Ok(Value::Null));
        for resolved in heard::<GotoResolved>(&recorder) {
            stage.handle(|ctx| plugin.on_goto_resolved(&resolved, ctx)).expect("handled");
        }
        let said: Vec<String> =
            heard::<UserNotification>(&recorder).into_iter().map(|said| said.message).collect();
        assert_eq!(said, ["No type definition found"], "the definition's answer is dropped");
    }

    #[test]
    fn a_closing_window_drops_the_answers_it_was_gathering() {
        let (mut plugin, mut to_first, mut to_second) = two_defining();
        let delivered = gather_definition(&mut plugin, WINDOW);
        let mut first = traffic(&mut to_first);
        let mut second = traffic(&mut to_second);

        plugin.on_window_closed(&WINDOW).expect("closes");

        assert_eq!(traffic(&mut to_first).cancelled, first.asked);
        assert_eq!(traffic(&mut to_second).cancelled, second.asked);
        first.replies.remove(0)(Err(RequestFailed::Cancelled));
        second.replies.remove(0)(Err(RequestFailed::Cancelled));
        assert!(!plugin.take_gathered(Feature::Definition, WINDOW, only(&delivered).id));
    }

    #[test]
    fn asking_where_no_server_watches_still_drops_the_answers_being_gathered() {
        let (mut plugin, mut to_first, mut to_second) = two_defining();
        let delivered = gather_definition(&mut plugin, WINDOW);
        let mut first = traffic(&mut to_first);
        let mut second = traffic(&mut to_second);

        let refused = plugin.ask_all::<DefinitionRequest, _>(
            WINDOW,
            OTHER_BUFFER,
            definition_question(),
            |_, result| result,
            |_: Gathered<Value>| panic!("nothing was asked"),
        );

        assert!(refused.is_err(), "buffer 2 has no server");
        assert_eq!(traffic(&mut to_first).cancelled, first.asked);
        assert_eq!(traffic(&mut to_second).cancelled, second.asked);
        first.replies.remove(0)(Ok(json!([])));
        second.replies.remove(0)(Err(RequestFailed::Cancelled));
        assert!(!plugin.take_gathered(Feature::Definition, WINDOW, only(&delivered).id));
    }

    /// Says `server` completes, and after which characters on their own.
    fn completing(plugin: &mut LspPlugin, server: &ServerKey, triggers: &[&str]) {
        let completion_triggers = triggers.iter().map(|t| t.to_string()).collect();
        let caps =
            Capabilities { completion: true, completion_triggers, ..Capabilities::default() };
        plugin.capabilities.insert(server.clone(), caps);
    }

    /// Asks for completions on behalf of window 1 as a keystroke typing `text` would.
    fn ask_completion_after(plugin: &mut LspPlugin, dispatch: &DispatchBus, text: &str) {
        let asked = Origin { buffer_id: BUFFER, source_generation: 0, epoch: 0 };
        let question = Question { anchor: None, asked, cursor: 0 };
        let position = Position { line: 0, character: 0 };
        plugin.ask_completion_at(dispatch, WINDOW, BUFFER, position, trigger_of(text), question);
    }

    /// Two connected servers on buffer 1 that complete names; only the second lists `.`.
    fn two_completing() -> (LspPlugin, UnboundedReceiver<Outbound>, UnboundedReceiver<Outbound>) {
        let (first, second) = (key("pyright"), key("ruff"));
        let mut plugin = LspPlugin::default();
        let to_first = plugin.servers.connect(first.clone());
        let to_second = plugin.servers.connect(second.clone());
        completing(&mut plugin, &first, &[]);
        completing(&mut plugin, &second, &["."]);
        track(&mut plugin, BUFFER, "/work/a.py", vec![first, second]);
        (plugin, to_first, to_second)
    }

    /// Every completion answer dispatched, as who sent it, its id and how many items, and every
    /// notification shown.
    #[derive(Default)]
    struct Heard {
        completions: std::sync::Mutex<Vec<(String, i64, usize)>>,
        shown: std::sync::Mutex<Vec<String>>,
    }

    impl DispatchSink for Heard {
        fn dispatch(&self, message: DispatchMessage) {
            let DispatchMessage::Event(event) = message else { return };
            if let Some(answer) = event.payload::<CompletionResolved>() {
                let heard = (answer.server.name.clone(), answer.asked_id, answer.items.len());
                self.completions.lock().expect("not poisoned").push(heard);
            }
            if let Some(notification) = event.payload::<UserNotification>() {
                self.shown.lock().expect("not poisoned").push(notification.message.clone());
            }
        }
    }

    #[test]
    fn a_completion_trigger_only_the_second_server_lists_asks_only_the_second() {
        let (mut plugin, mut to_first, mut to_second) = two_completing();

        ask_completion_after(&mut plugin, &silent(), ".");

        assert!(traffic(&mut to_first).asked.is_empty(), "it did not name `.`");
        assert_eq!(traffic(&mut to_second).asked.len(), 1);
    }

    #[test]
    fn a_name_character_asks_every_server_that_completes() {
        let (mut plugin, mut to_first, mut to_second) = two_completing();

        ask_completion_after(&mut plugin, &silent(), "a");

        assert_eq!(traffic(&mut to_first).asked.len(), 1);
        assert_eq!(traffic(&mut to_second).asked.len(), 1);
    }

    #[test]
    fn asking_for_completions_takes_back_every_server_s_last_question() {
        let (mut plugin, mut to_first, mut to_second) = two_completing();
        ask_completion_after(&mut plugin, &silent(), "a");
        let mut first = traffic(&mut to_first);
        let second = traffic(&mut to_second);

        ask_completion_after(&mut plugin, &silent(), ".");

        let first_now = traffic(&mut to_first);
        assert!(first_now.asked.is_empty(), "it did not name `.`");
        assert_eq!(first_now.cancelled, first.asked, "its old answer would land otherwise");
        assert_eq!(traffic(&mut to_second).cancelled, second.asked);
        first.replies.remove(0)(Err(RequestFailed::Cancelled));
        assert!(!plugin.take_answer(WINDOW, Feature::Completion, first.asked[0]), "taken back");
    }

    #[test]
    fn a_completion_question_no_server_takes_still_takes_back_the_last() {
        let (mut plugin, mut to_first, mut to_second) = two_completing();
        ask_completion_after(&mut plugin, &silent(), "a");
        let first = traffic(&mut to_first);
        let second = traffic(&mut to_second);

        ask_completion_after(&mut plugin, &silent(), "(");

        assert_eq!(traffic(&mut to_first).cancelled, first.asked, "nobody lists `(`");
        assert_eq!(traffic(&mut to_second).cancelled, second.asked);
        assert!(!plugin.take_answer(WINDOW, Feature::Completion, first.asked[0]), "taken back");
    }

    #[test]
    fn a_failing_completion_server_says_nothing_and_its_question_is_answered() {
        let server = key("pyright");
        let mut plugin = LspPlugin::default();
        let mut to_server = plugin.servers.connect(server.clone());
        completing(&mut plugin, &server, &[]);
        track(&mut plugin, BUFFER, "/work/a.py", vec![server]);
        let heard = Arc::new(Heard::default());

        ask_completion_after(&mut plugin, &DispatchBus::new(heard.clone()), "a");
        let mut asked = traffic(&mut to_server);
        asked.replies.remove(0)(Err(RequestFailed::Server {
            method: "textDocument/completion".into(),
            code: -32603,
            message: "internal error".into(),
        }));

        assert!(heard.shown.lock().expect("not poisoned").is_empty(), "no toast per keystroke");
        let answers = heard.completions.lock().expect("not poisoned").clone();
        assert_eq!(answers, [("pyright".to_string(), asked.asked[0], 0)], "an empty answer");
        assert!(plugin.take_answer(WINDOW, Feature::Completion, asked.asked[0]));
        assert!(plugin.in_flight.is_empty());
    }

    /// Taking one server's answer, empty or not, cancels nothing: the other's is still taken.
    #[test]
    fn taking_one_server_s_answer_leaves_the_other_s_question_out() {
        let (mut plugin, mut to_first, mut to_second) = two_completing();
        let heard = Arc::new(Heard::default());
        ask_completion_after(&mut plugin, &DispatchBus::new(heard.clone()), "a");
        let mut first = traffic(&mut to_first);
        let mut second = traffic(&mut to_second);

        first.replies.remove(0)(Ok(json!([])));
        assert!(plugin.take_answer(WINDOW, Feature::Completion, first.asked[0]));
        second.replies.remove(0)(Ok(json!([{ "label": "append" }])));

        assert!(traffic(&mut to_second).cancelled.is_empty());
        assert!(plugin.take_answer(WINDOW, Feature::Completion, second.asked[0]));
        let answers = heard.completions.lock().expect("not poisoned").clone();
        assert_eq!(
            answers,
            [("pyright".to_string(), first.asked[0], 0), ("ruff".to_string(), second.asked[0], 1)]
        );
    }

    /// Says `server` shows signatures, opened by `triggers`.
    fn signing(plugin: &mut LspPlugin, server: &ServerKey, triggers: &[&str]) {
        let signature_triggers = triggers.iter().map(|t| t.to_string()).collect();
        let caps =
            Capabilities { signature_help: true, signature_triggers, ..Capabilities::default() };
        plugin.capabilities.insert(server.clone(), caps);
    }

    /// `text` typed at the end of `buffer_id` in window 1.
    fn typing(buffer_id: BufferId, text: &str) -> BufferEdit {
        let start = Rope::from_str("max");
        let txn = Transaction::change(&start, [(3, 3, Some(text.into()))].into_iter());
        BufferEdit::new(
            buffer_id,
            txn.changes().clone(),
            1,
            Some(WINDOW),
            Some(ModeId::new("test.insert")),
        )
    }

    /// Asks `server` about the call being typed, as `ask_signature_help` does once it has a
    /// cursor, and hands back the id it was asked under.
    fn ask_signature_of(plugin: &mut LspPlugin, server: &ServerKey) -> i64 {
        let mut asked = None;
        plugin
            .ask_one::<SignatureHelpRequest>(
                &silent(),
                WINDOW,
                BUFFER,
                server,
                signature_question(),
                |id| {
                    asked = Some(id);
                    Box::new(|_| ())
                },
            )
            .expect("asked");
        asked.expect("an id")
    }

    /// `server`'s answer to the question asked under `asked_id`, naming a call.
    fn signature_from(server: &ServerKey, asked_id: i64) -> ResolvedSignature {
        let signature = signature::Signature {
            label: "max(a, b)".into(),
            active: None,
            documentation: None,
            language: None,
        };
        ResolvedSignature {
            asked_id,
            server: server.clone(),
            buffer_id: BUFFER,
            signature: Some(signature),
            typed_in: Some(ModeId::new("test.insert")),
        }
    }

    #[test]
    fn a_signature_trigger_only_the_second_server_lists_opens_on_the_second_and_stays_there() {
        let (first, second) = (key("pyright"), key("ruff"));
        let mut plugin = LspPlugin::default();
        let _to_second = plugin.servers.connect(second.clone());
        signing(&mut plugin, &first, &["<"]);
        signing(&mut plugin, &second, &["("]);
        track(&mut plugin, BUFFER, "/work/a.py", vec![first.clone(), second.clone()]);

        let opening = plugin.signature_server(&typing(BUFFER, "("), false).expect("a `(` asks");
        assert_eq!(opening, second, "only the second named `(`");
        let asked_id = ask_signature_of(&mut plugin, &opening);
        assert!(plugin.hear_signature(WINDOW, &signature_from(&opening, asked_id)));

        assert_eq!(
            plugin.signature_server(&typing(BUFFER, "1"), true),
            Some(second),
            "the argument being typed is asked of the server showing the call"
        );
    }

    #[test]
    fn an_open_signature_keeps_its_server_for_triggers_it_names() {
        let (first, second) = (key("pyright"), key("ruff"));
        let mut plugin = LspPlugin::default();
        let _to_second = plugin.servers.connect(second.clone());
        signing(&mut plugin, &first, &["(", "<"]);
        signing(&mut plugin, &second, &["("]);
        track(&mut plugin, BUFFER, "/work/a.py", vec![first.clone(), second.clone()]);
        let asked_id = ask_signature_of(&mut plugin, &second);
        assert!(plugin.hear_signature(WINDOW, &signature_from(&second, asked_id)));

        assert_eq!(
            plugin.signature_server(&typing(BUFFER, "("), true),
            Some(second),
            "both name `(`, and the second is showing the call"
        );
        assert_eq!(
            plugin.signature_server(&typing(BUFFER, "<"), true),
            Some(first),
            "only the first names `<`"
        );
    }

    #[test]
    fn a_closed_signature_panel_no_longer_steers_triggers() {
        let (first, second) = (key("pyright"), key("ruff"));
        let mut plugin = LspPlugin::default();
        let _to_second = plugin.servers.connect(second.clone());
        signing(&mut plugin, &first, &["("]);
        signing(&mut plugin, &second, &["(", "<"]);
        track(&mut plugin, BUFFER, "/work/a.py", vec![first.clone(), second.clone()]);
        let asked_id = ask_signature_of(&mut plugin, &second);
        assert!(plugin.hear_signature(WINDOW, &signature_from(&second, asked_id)));

        // Left behind when the panel closed itself, on Esc say.
        assert_eq!(plugin.signature_server(&typing(BUFFER, "("), false), Some(first));
        assert_eq!(plugin.signature_server(&typing(BUFFER, "1"), false), None);
    }

    #[test]
    fn a_signature_server_the_edited_buffer_lacks_is_not_asked() {
        let (rust, typescript) = (key("rust-analyzer"), key("tsserver"));
        let mut plugin = LspPlugin::default();
        let _to_rust = plugin.servers.connect(rust.clone());
        signing(&mut plugin, &rust, &["("]);
        signing(&mut plugin, &typescript, &["("]);
        track(&mut plugin, BUFFER, "/work/a.rs", vec![rust.clone()]);
        track(&mut plugin, OTHER_BUFFER, "/work/b.ts", vec![typescript.clone()]);
        let asked_id = ask_signature_of(&mut plugin, &rust);
        assert!(plugin.hear_signature(WINDOW, &signature_from(&rust, asked_id)));

        // Whatever the panel says, rust-analyzer does not serve this file.
        assert_eq!(plugin.signature_server(&typing(OTHER_BUFFER, "("), true), Some(typescript));
    }

    #[test]
    fn nothing_asks_about_a_call_until_a_trigger_opens_one() {
        let server = key("rust-analyzer");
        let mut plugin = LspPlugin::default();
        signing(&mut plugin, &server, &["("]);
        track(&mut plugin, BUFFER, "/work/a.rs", vec![server]);

        assert_eq!(plugin.signature_server(&typing(BUFFER, "1"), false), None);
    }

    #[test]
    fn a_superseded_signature_answer_is_dropped() {
        let server = key("rust-analyzer");
        let mut plugin = LspPlugin::default();
        let _to_server = plugin.servers.connect(server.clone());
        signing(&mut plugin, &server, &["("]);
        track(&mut plugin, BUFFER, "/work/a.rs", vec![server.clone()]);

        let superseded = ask_signature_of(&mut plugin, &server);
        let current = ask_signature_of(&mut plugin, &server);

        assert!(!plugin.hear_signature(WINDOW, &signature_from(&server, superseded)));
        assert!(plugin.showing_signature.is_empty(), "it opened nothing");
        assert!(plugin.hear_signature(WINDOW, &signature_from(&server, current)));
        assert!(
            !plugin.hear_signature(WINDOW, &signature_from(&server, current)),
            "already answered"
        );
    }

    #[test]
    fn asking_another_server_takes_back_the_question_the_first_still_has() {
        let (first, second) = (key("first"), key("second"));
        let mut plugin = LspPlugin::default();
        let mut to_first = plugin.servers.connect(first.clone());
        let _to_second = plugin.servers.connect(second.clone());
        signing(&mut plugin, &first, &["("]);
        signing(&mut plugin, &second, &["<"]);
        track(&mut plugin, BUFFER, "/work/a.rs", vec![first.clone(), second.clone()]);

        let superseded = ask_signature_of(&mut plugin, &first);
        let current = ask_signature_of(&mut plugin, &second);

        assert_eq!(traffic(&mut to_first).cancelled, [superseded]);
        assert!(!plugin.hear_signature(WINDOW, &signature_from(&first, superseded)));
        assert!(plugin.hear_signature(WINDOW, &signature_from(&second, current)));
    }

    #[test]
    fn a_server_that_goes_stops_being_asked_about_the_call_it_showed() {
        let server = key("rust-analyzer");
        let mut plugin = LspPlugin::default();
        let _to_server = plugin.servers.connect(server.clone());
        signing(&mut plugin, &server, &["("]);
        track(&mut plugin, BUFFER, "/work/a.rs", vec![server.clone()]);
        let asked_id = ask_signature_of(&mut plugin, &server);
        assert!(plugin.hear_signature(WINDOW, &signature_from(&server, asked_id)));

        plugin.forget(&server);

        assert_eq!(plugin.signature_server(&typing(BUFFER, "1"), true), None, "its panel still up");
    }
}
