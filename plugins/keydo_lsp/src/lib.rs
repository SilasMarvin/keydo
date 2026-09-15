//! Language server support.
//!
//! Server results that describe positions are stored as marks, so they keep pointing at the
//! right text as the buffer is edited. Nothing is mapped forward by hand: a result is
//! resolved against the rope once, when it arrives, and the marktree carries it from there
//! until the server publishes again.

mod apply;
mod capabilities;
pub mod code_action;
mod config;
mod decoration;
mod diagnostic;
pub mod format;
pub mod goto;
mod gutter;
pub mod hover;
mod jsonrpc;
mod loading;
mod picker;
mod position;
mod progress;
pub mod references;
pub mod rename;
mod server;
mod status;
pub mod symbol;
mod transport;
mod uri;
mod workspace;

use std::collections::HashMap;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use keydo_core::action::ActionRequest;
use keydo_core::action::ParsedActionParams;
use keydo_core::action::PluginActionOutcome;
use keydo_core::action::PluginActionResult;
use keydo_core::buffer::BufferId;
use keydo_core::buffer::core::BufferSource;
use keydo_core::buffer::core::FileLoad;
use keydo_core::buffer::events::BufferEdit;
use keydo_core::buffer::events::ClosedBuffer;
use keydo_core::buffer::events::EditedBuffer;
use keydo_core::buffer::events::OpenedBuffer;
use keydo_core::buffer::events::RefreshedBuffer;
use keydo_core::buffer::events::SavedBuffer;
use keydo_core::buffer::store::BufferStore;
use keydo_core::context::ExecutionContext;
use keydo_core::context::KeydoContext;
use keydo_core::dispatch::DispatchBus;
use keydo_core::event::Global;
use keydo_core::event::KeydoEvent;
use keydo_core::idle::EditorIdle;
use keydo_core::indent::IndentStyle;
use keydo_core::keymap::LayerId;
use keydo_core::notification::Notification;
use keydo_core::notification::UserNotification;
use keydo_core::plugin::Plugin;
use keydo_core::plugin::PluginRegistrar;
use keydo_core::plugin::PluginResult;
use keydo_core::plugin::deps::anyhow;
use keydo_core::tui::widget::ViewContext;
use keydo_core::tui::widget::editor::Editor;
use keydo_core::window::RenderHandle;
use keydo_core::window::WindowClosed;
use keydo_core::window::WindowId;
use keydo_core::window::WindowOpened;
use keydo_core_actions::FilePosition;
use keydo_core_actions::OpenFile;
use keydo_core_actions::OpenFileArgs;
use serde_json::Value;

use crate::apply::ApplyEdits;
use crate::apply::ApplyEditsArgs;
use crate::apply::Origin;
use crate::apply::ResolvedEdit;
use crate::capabilities::Capabilities;
use crate::capabilities::Feature;
use crate::capabilities::LearnedCapabilities;
use crate::capabilities::ServerCapabilities;
use crate::code_action::CodeActionsResolved;
use crate::code_action::ResolvedCodeActions;
use crate::config::Config;
use crate::decoration::DiagnosticDecorationProvider;
use crate::diagnostic::DiagnosticsPublished;
use crate::diagnostic::DiagnosticsReported;
use crate::diagnostic::DiagnosticsStale;
use crate::format::FormattingResolved;
use crate::format::ResolvedFormatting;
use crate::goto::DefinitionResolved;
use crate::goto::ResolvedDefinition;
use crate::gutter::DiagnosticGutter;
use crate::hover::HoverResolved;
use crate::hover::ResolvedHover;
use crate::hover::ShowHover;
use crate::hover::ShowHoverArgs;
use crate::hover::panel::HoverPanel;
use crate::loading::LoadingWidget;
use crate::picker::Parked;
use crate::references::ReferencesResolved;
use crate::references::ResolvedReferences;
use crate::rename::RenameRequest;
use crate::rename::RenameRequested;
use crate::rename::RenameResolved;
use crate::server::Notice;
use crate::server::RequestFailed;
use crate::server::Servers;
use crate::status::Counts;
use crate::status::ServerKey;
use crate::status::ServerStatusChanged;
use crate::symbol::DocumentSymbolsResolved;
use crate::symbol::ResolvedSymbols;

/// A buffer the servers have been told about, so an edit can be forwarded without going back
/// to the config or re-deriving the language.
struct Tracked {
    uri: String,
    /// The same file as `uri`, kept decoded because every publish arrives keyed by path.
    path: PathBuf,
    /// What the servers were told this document is, so it can be announced again under a new
    /// name or to a new process without deriving the language a second time.
    language_id: String,
    /// The servers this buffer was opened against.
    servers: Vec<ServerKey>,
}

/// A list of places waiting for someone to choose from it. Find references and goto both
/// park one; the title is what tells the reader which.
struct ParkedLocations {
    title: String,
    targets: Vec<goto::Target>,
}

/// A code action answer waiting for someone to choose from it.
struct ParkedActions {
    /// The server that offered these: the one that offered is the one that can resolve.
    attached: ServerKey,
    /// The buffer they were offered for, and the version it was at when they were asked for.
    origin: Origin,
    offered: Vec<code_action::Offered>,
}

/// Where the primary selection is, in the shapes the requests want.
struct Selected {
    /// The cursor as a char offset, which is what a hover answer is checked against.
    offset: usize,
    /// The cursor in the coordinates a server speaks.
    position: position::Position,
    /// The whole selection, which is the difference between being offered "extract into
    /// function" and not.
    range: position::Range,
}

/// What one feature does with one server's answer. Built per server, because an answer may need
/// to name the server that gave it.
type OnResult = Box<dyn FnOnce(Value) + Send>;

/// A server finished with a question — answered it, or refused it. Dispatched from the server's
/// task, because that is where a request ends.
struct RequestSettled;

impl KeydoEvent for RequestSettled {
    type Scope = Global;
    type Payload = SettledRequest;
}

struct SettledRequest {
    attached: ServerKey,
    feature: Feature,
}

#[derive(Default)]
pub struct LspPlugin {
    config: Config,
    servers: Servers,
    tracked: HashMap<BufferId, Tracked>,
    /// What every server has said is wrong with the files that are open, and which of them
    /// are waiting to be asked again.
    diagnostics: diagnostic::Tracker,
    /// The question each server is still working on, per feature, so a second one supersedes
    /// rather than races the first. Two answers to one question is two jumps, or two pickers.
    in_flight: HashMap<(ServerKey, Feature), i64>,
    /// The same, for a project search — where superseding matters most, because a question
    /// goes out every time the query changes. Keyed by the search as well as the server: two
    /// searches can be open, and neither supersedes the other's questions.
    in_flight_workspace_symbols: HashMap<(u64, ServerKey), i64>,
    /// Answers waiting for the pickers that will show them.
    references: Parked<ParkedLocations>,
    /// The same, for code actions — but read past the picker opening rather than claimed by
    /// it. A row names the action it would take instead of carrying it, so the offers have to
    /// still be here when one is chosen.
    code_actions: Parked<ParkedActions>,
    /// The same, for this file's symbols.
    document_symbols: Parked<Vec<symbol::Symbol>>,
    /// Where the open project searches are putting their results. Set by a picker each time
    /// its query changes and read by whatever answers, which is how an answer reaches a window
    /// that was not there when the question was framed.
    workspace_symbol_results: symbol::Results,
    /// What to number the next project search. Nothing is parked for one — there is no answer
    /// until there is a query — but two open searches still have to be told apart.
    next_search: u64,
    /// Each window's hover panel: one per window, so these are also every open window there is.
    hover_panels: HashMap<WindowId, RenderHandle<HoverPanel>>,
    /// What each running server said it can do, so a feature it never offered is reported as
    /// that rather than sent and failed.
    capabilities: HashMap<ServerKey, Capabilities>,
    /// Whether the loading panels' animation is already running. One ticker drives every
    /// window's panel, so this is what keeps there being exactly one.
    ticking: Arc<AtomicBool>,
}

impl LspPlugin {
    pub fn new() -> Self {
        Self::default()
    }

    fn on_buffer_opened(
        &mut self,
        buffer_id: &BufferId,
        ctx: &mut dyn KeydoContext,
    ) -> PluginResult {
        let Some(buffer_arc) = ctx.buffers().get(*buffer_id) else {
            return Ok(());
        };
        let (path, language_id, version, text) = {
            let buffer = buffer_arc.read();
            let BufferSource::File { path, load } = &buffer.source else {
                // A scratch buffer has no URI to name, so no server can be told about it.
                return Ok(());
            };
            // A picker preview is a few hundred lines of a file, loaded to be looked at. The
            // protocol has one document per URI and the client's text is its truth, so
            // announcing a fragment would replace the server's view of the whole file with it
            // — and arrowing down a file list would do that to every file in turn.
            if !matches!(load, FileLoad::Complete) {
                tracing::trace!(path = %path.display(), "not telling servers about a partial load");
                return Ok(());
            }
            let Some(language) = buffer.language.as_ref() else {
                return Ok(());
            };
            (
                path.clone(),
                language.config.name.clone(),
                buffer.history.mutation_epoch() as i64,
                buffer.rope.to_string(),
            )
        };

        let configured: Vec<(String, config::ServerConfig)> = self
            .config
            .servers_for(&language_id)
            .into_iter()
            .map(|(name, server)| (name.to_string(), server.clone()))
            .collect();
        if configured.is_empty() {
            return Ok(());
        }

        // Servers report diagnostics against their own canonical path, so a buffer opened
        // through a symlink would never match what comes back. Canonicalize once, here, and
        // let both the URI we send and the path we match on come from it.
        let path = path.canonicalize().unwrap_or(path);
        // Reopening a file — a new split, or a window replacing a closed one — fires this
        // again for a document the server already holds. Telling it twice is an error on its
        // side, and the buffer's marks survived anyway, so only the tracking is refreshed.
        let already_open = !self.buffers_for_path(&path).is_empty();

        let editor_root = ctx.workspace().active_root().clone();
        let uri = uri::from_path(&path);
        let mut started = Vec::new();
        for (name, server) in configured {
            let root = server.root_for(&path, &editor_root);
            match self.servers.ensure_started(&name, &server, &root, ctx.dispatch()) {
                Ok(true) => {
                    tracing::info!(server = %name, root = %root.display(), "starting language server");
                    let attached = ServerKey { name: name.clone(), root: root.clone() };
                    self.reannounce(&attached, ctx.buffers());
                }
                Ok(false) => {}
                Err(err) => {
                    tracing::error!(server = %name, "could not start: {err}");
                    continue;
                }
            }
            if !already_open {
                self.servers.notify(
                    &name,
                    &root,
                    Notice::DidOpen {
                        uri: uri.clone(),
                        language_id: language_id.clone(),
                        version,
                        text: text.clone(),
                    },
                );
            }
            started.push(ServerKey { name, root });
        }
        if started.is_empty() {
            return Ok(());
        }

        // A file the servers already diagnosed — the picker previewed it, or this is a second
        // view of something already open — gets what they last said right now. Nothing else
        // would prompt a publish: the servers hold this document already and see no change.
        for (provider, diagnostics) in self.diagnostics.stored(&path) {
            diagnostic::apply(&mut buffer_arc.write(), provider, diagnostics);
        }

        self.tracked.insert(*buffer_id, Tracked { uri, path, language_id, servers: started });
        // A server that answers diagnostics on request says nothing until asked, so a file
        // just opened would sit undiagnosed until its first keystroke.
        self.diagnostics.due(*buffer_id);
        Ok(())
    }

    /// Tells the servers a file is gone once the last buffer holding it closes. A file open in
    /// two places is still open after one of them goes, so the notice waits for the last: a
    /// server that is told a document closed drops its diagnostics for it.
    fn on_buffer_closed(&mut self, buffer_id: &BufferId) -> PluginResult {
        let Some(closed) = self.tracked.remove(buffer_id) else {
            return Ok(());
        };
        if !self.buffers_for_path(&closed.path).is_empty() {
            return Ok(());
        }

        self.diagnostics.forget_file(&closed.path);
        for attached in &closed.servers {
            self.servers.notify(
                &attached.name,
                &attached.root,
                Notice::DidClose { uri: closed.uri.clone() },
            );
            // A language server with nothing open is a long-running process holding a whole
            // project's analysis for nobody. Starting one again is slow, but paying that when
            // a file is reopened beats paying for it the whole time it is not.
            if !self.tracked.values().any(|tracked| tracked.servers.contains(attached)) {
                tracing::info!(server = %attached.name, "last document closed; winding down");
                self.servers.shutdown(&attached.name, &attached.root);
                self.forget(attached);
            }
        }
        Ok(())
    }

    /// Drops everything held on behalf of a server that is no longer there.
    ///
    /// Its capabilities most of all: while they are still here `offers` keeps saying yes, so
    /// every request is sent to a connection that is gone and comes back as "no language
    /// server here offers that" — the one thing that is not wrong.
    fn forget(&mut self, attached: &ServerKey) {
        self.capabilities.remove(attached);
        self.diagnostics.forget_comparisons(attached);
        self.in_flight.retain(|(server, _), _| server != attached);
        self.in_flight_workspace_symbols.retain(|(_, server), _| server != attached);
    }

    /// Tells a server that has just started about the documents that were already open.
    ///
    /// A server that crashed is dropped and started again by the next buffer that needs one,
    /// with an empty document map. Every file open before the crash is then a URI the new
    /// process has never heard of, and every later change, hover and goto names it.
    fn reannounce(&mut self, attached: &ServerKey, buffers: &BufferStore) {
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
                    version: buffer.history.mutation_epoch() as i64,
                    text: buffer.rope.to_string(),
                }
            };
            self.servers.notify(&attached.name, &attached.root, notice);
        }
    }

    fn on_buffer_edited(&mut self, edit: &BufferEdit, ctx: &mut dyn KeydoContext) -> PluginResult {
        let Some(tracked) = self.tracked.get(&edit.buffer_id) else {
            return Ok(());
        };
        let Some(buffer_arc) = ctx.buffers().get(edit.buffer_id) else {
            return Ok(());
        };
        let text = buffer_arc.read().rope.to_string();
        let notice =
            Notice::DidChange { uri: tracked.uri.clone(), version: edit.version as i64, text };
        for attached in tracked.servers.clone() {
            self.servers.notify(&attached.name, &attached.root, notice.clone());
        }
        self.diagnostics.due(edit.buffer_id);
        Ok(())
    }

    /// Tells the servers what a buffer now holds after it was reloaded from disk.
    ///
    /// A refresh replaces the rope wholesale and clears every mark, so without this the server
    /// keeps analysing the text from before the reload and every position it reports — every
    /// squiggle, hover and jump — is computed against a file that is no longer there.
    fn on_buffer_refreshed(
        &mut self,
        buffer_id: &BufferId,
        ctx: &mut dyn KeydoContext,
    ) -> PluginResult {
        let Some(tracked) = self.tracked.get(buffer_id) else {
            return Ok(());
        };
        let Some(buffer_arc) = ctx.buffers().get(*buffer_id) else {
            return Ok(());
        };
        let path = tracked.path.clone();
        let (version, text) = {
            let buffer = buffer_arc.read();
            (buffer.history.mutation_epoch() as i64, buffer.rope.to_string())
        };
        let notice = Notice::DidChange { uri: tracked.uri.clone(), version, text };
        for attached in tracked.servers.clone() {
            self.servers.notify(&attached.name, &attached.root, notice.clone());
        }
        // The refresh cleared every mark. A server that pushes and sees the same text back
        // republishes nothing, so the file would read clean with its errors still in it.
        for (provider, diagnostics) in self.diagnostics.stored(&path) {
            diagnostic::apply(&mut buffer_arc.write(), provider, diagnostics);
        }
        self.diagnostics.due(*buffer_id);
        Ok(())
    }

    /// A save is what makes rust-analyzer run `cargo check`, so the notification is the
    /// difference between diagnostics appearing and never appearing.
    fn on_buffer_saved(
        &mut self,
        buffer_id: &BufferId,
        _ctx: &mut dyn KeydoContext,
    ) -> PluginResult {
        let Some(tracked) = self.tracked.get(buffer_id) else {
            return Ok(());
        };
        let uri = tracked.uri.clone();
        for attached in tracked.servers.clone() {
            self.servers.notify(
                &attached.name,
                &attached.root,
                Notice::DidSave { uri: uri.clone() },
            );
        }
        Ok(())
    }

    fn on_server_capabilities(&mut self, learned: &LearnedCapabilities) -> PluginResult {
        let attached = ServerKey { name: learned.server.clone(), root: learned.root.clone() };
        self.capabilities.insert(attached, learned.capabilities.clone());
        Ok(())
    }

    /// Asks every server attached to `buffer_id` that offers `feature` the same question.
    ///
    /// Each server is asked at most one question per feature at a time: a second supersedes the
    /// first, because two answers to one question is two jumps or two pickers over each other.
    /// `answer` says what this feature does with one server's reply and nothing else — who to
    /// ask, what to supersede and what to say when a server refuses are the same for all of
    /// them.
    fn ask(
        &mut self,
        ctx: &mut dyn ExecutionContext,
        buffer_id: BufferId,
        feature: Feature,
        method: &'static str,
        params: Value,
        mut answer: impl FnMut(&ServerKey) -> OnResult,
    ) -> PluginActionResult {
        let Some(tracked) = self.tracked.get(&buffer_id) else {
            return Ok(PluginActionOutcome::Done);
        };
        let servers: Vec<ServerKey> = tracked.servers.clone();
        let bus = ctx.dispatch().clone();
        let mut asked = false;
        // A server that offers the feature but has no connection left to carry the question.
        // Named, because "nobody here does that" would be the one thing that is not wrong.
        let mut unreachable = None;
        for attached in servers {
            if !self.offers(&attached, feature) {
                continue;
            }
            let key = (attached.clone(), feature);
            if let Some(previous) = self.in_flight.remove(&key) {
                self.servers.cancel(&attached.name, &attached.root, previous);
            }
            let take = answer(&attached);
            let dispatch = bus.clone();
            let settled = attached.clone();
            let server_name = attached.name.clone();
            let id = self.servers.request(
                &attached.name,
                &attached.root,
                method,
                params.clone(),
                Box::new(move |reply| {
                    match reply {
                        Ok(result) => take(result),
                        // A superseded question is not a failure: the user asked again, which
                        // is the answer they wanted, and whoever cancelled it took its id.
                        Err(RequestFailed::Cancelled) => return,
                        Err(failure) => Self::report_failure(&dispatch, &server_name, &failure),
                    }
                    dispatch.dispatch_event::<RequestSettled>(SettledRequest {
                        attached: settled,
                        feature,
                    });
                }),
            );
            // `None` means the connection was gone, so nothing was asked and nothing will
            // answer. Counting it would leave the user with neither an answer nor an error.
            let Some(id) = id else {
                unreachable = Some(attached.name);
                continue;
            };
            self.in_flight.insert(key, id);
            asked = true;
        }
        if asked {
            return Ok(PluginActionOutcome::Done);
        }
        match unreachable {
            Some(server) => Err(anyhow::anyhow!("{server} is not running")),
            None => Err(anyhow::anyhow!("No language server here offers {}", feature.label())),
        }
    }

    /// Lets go of a question that has been answered, so the next one does not cancel an id the
    /// server has already finished with.
    fn on_request_settled(&mut self, settled: &SettledRequest) -> PluginResult {
        self.in_flight.remove(&(settled.attached.clone(), settled.feature));
        Ok(())
    }

    /// Asks every attached server that offers it where the symbol under the cursor is defined.
    ///
    /// The window is captured here, while we are in it, and travels with the request: the
    /// answer arrives on the server's task, which has no window of its own to jump in.
    pub(crate) fn goto_definition(
        &mut self,
        _payload: &(),
        ctx: &mut dyn ExecutionContext,
    ) -> PluginActionResult {
        let window_id = ctx.window_dispatch().window_id();
        let Some(buffer_id) = ctx.window().active_buffer_id() else {
            return Ok(PluginActionOutcome::Done);
        };
        let Some(at) = self.selected(buffer_id, ctx) else {
            return Ok(PluginActionOutcome::Done);
        };
        let Some(tracked) = self.tracked.get(&buffer_id) else {
            return Ok(PluginActionOutcome::Done);
        };
        let params = serde_json::json!({
            "textDocument": { "uri": tracked.uri },
            "position": at.position,
        });
        let dispatch = ctx.dispatch().clone();
        self.ask(ctx, buffer_id, Feature::Definition, "textDocument/definition", params, |_| {
            let dispatch = dispatch.clone();
            Box::new(move |result| {
                let mut targets = goto::all_targets(&result);
                match targets.len() {
                    // The same shape of failure as a server that does not offer goto at all,
                    // which is already reported as an error.
                    0 => dispatch.dispatch_event::<UserNotification>(Notification::error(
                        "No definition found",
                    )),
                    // One answer is not a list. Opening a picker to press Enter on its only row
                    // would be asking for a second key press to do what the first one already
                    // said.
                    1 => dispatch.dispatch_event::<DefinitionResolved>(ResolvedDefinition {
                        window_id,
                        target: targets.remove(0),
                    }),
                    // A trait method, a macro, an item behind two cfgs: more than one place is
                    // a real answer, and taking the first of them silently picks for the user.
                    _ => dispatch.dispatch_event::<ReferencesResolved>(ResolvedReferences {
                        window_id,
                        title: "Definitions".into(),
                        targets,
                    }),
                }
            })
        })
    }

    /// Asks the server to reformat this document.
    pub(crate) fn format(
        &mut self,
        _payload: &(),
        ctx: &mut dyn ExecutionContext,
    ) -> PluginActionResult {
        let window_id = ctx.window_dispatch().window_id();
        let Some(buffer_id) = ctx.window().active_buffer_id() else {
            return Ok(PluginActionOutcome::Done);
        };
        let Some(buffer_arc) = ctx.buffers().get(buffer_id) else {
            return Ok(PluginActionOutcome::Done);
        };
        let editor_config = &ctx.config().editor;
        let indent_width = editor_config.indent_width as u64;
        let insert_spaces = !matches!(editor_config.indent_style, IndentStyle::Tabs);
        let origin = Origin { buffer_id, epoch: buffer_arc.read().history.mutation_epoch() };
        let Some(tracked) = self.tracked.get(&buffer_id) else {
            return Ok(PluginActionOutcome::Done);
        };

        let uri = tracked.uri.clone();
        let servers: Vec<ServerKey> = tracked.servers.clone();
        let dispatch = ctx.dispatch().clone();
        // One formatter: two servers both reformatting the same file would fight.
        let Some(attached) =
            servers.into_iter().find(|attached| self.offers(attached, Feature::Formatting))
        else {
            return Err(anyhow::anyhow!(
                "No language server here offers {}",
                Feature::Formatting.label()
            ));
        };
        let params = serde_json::json!({
            "textDocument": { "uri": uri },
            "options": { "tabSize": indent_width, "insertSpaces": insert_spaces },
        });
        let server_name = attached.name.clone();
        self.servers.request(
            &attached.name,
            &attached.root,
            "textDocument/formatting",
            params,
            Box::new(move |answer| match answer {
                Ok(result) => {
                    let edits = format::edits_of(&result);
                    if !edits.is_empty() {
                        dispatch.dispatch_event::<FormattingResolved>(ResolvedFormatting {
                            window_id,
                            origin,
                            edits,
                        });
                    }
                }
                Err(RequestFailed::Cancelled) => {}
                Err(failure) => Self::report_failure(&dispatch, &server_name, &failure),
            }),
        );
        Ok(PluginActionOutcome::Done)
    }

    /// Hands formatting edits to the window that asked for them.
    fn on_formatting_resolved(
        &mut self,
        resolved: &ResolvedFormatting,
        ctx: &mut dyn KeydoContext,
    ) -> PluginResult {
        let request = ActionRequest::typed_widget::<ApplyEdits, _>(ApplyEditsArgs {
            buffer_id: resolved.origin.buffer_id,
            base_epoch: resolved.origin.epoch,
            edits: serde_json::to_string(&resolved.edits)?,
        })?;
        if let Some(invocation) = request.resolve(ctx.action_registry())? {
            ctx.dispatch().dispatch_action_to(resolved.window_id, invocation);
        }
        Ok(())
    }

    /// Asks what the symbol under the cursor is.
    pub(crate) fn hover(
        &mut self,
        _payload: &(),
        ctx: &mut dyn ExecutionContext,
    ) -> PluginActionResult {
        let window_id = ctx.window_dispatch().window_id();
        let Some(buffer_id) = ctx.window().active_buffer_id() else {
            return Ok(PluginActionOutcome::Done);
        };
        let Some(at) = self.selected(buffer_id, ctx) else {
            return Ok(PluginActionOutcome::Done);
        };
        let Some(tracked) = self.tracked.get(&buffer_id) else {
            return Ok(PluginActionOutcome::Done);
        };
        let params = serde_json::json!({
            "textDocument": { "uri": tracked.uri },
            "position": at.position,
        });
        let dispatch = ctx.dispatch().clone();
        self.ask(ctx, buffer_id, Feature::Hover, "textDocument/hover", params, |_| {
            let dispatch = dispatch.clone();
            Box::new(move |result| {
                if let Some(contents) = hover::contents_of(&result) {
                    dispatch.dispatch_event::<HoverResolved>(ResolvedHover {
                        window_id,
                        asked_at: at.offset,
                        contents,
                    });
                }
            })
        })
    }

    /// Shows what a server said, unless the cursor has moved since it was asked.
    ///
    /// A hover describes one position. An answer that arrives after the cursor has left it is
    /// about somewhere the user is no longer looking, and showing it would be a lie rather
    /// than a delay.
    fn on_hover_resolved(
        &mut self,
        resolved: &ResolvedHover,
        ctx: &mut dyn KeydoContext,
    ) -> PluginResult {
        let request = ActionRequest::typed_plugin::<ShowHover, _>(ShowHoverArgs {
            asked_at: resolved.asked_at,
            contents: resolved.contents.clone(),
        })?;
        if let Some(invocation) = request.resolve(ctx.action_registry())? {
            ctx.dispatch().dispatch_action_to(resolved.window_id, invocation);
        }
        Ok(())
    }

    /// Puts the answer in this window's panel, if the cursor is still where it was asked.
    pub(crate) fn show_hover(
        &mut self,
        payload: &ParsedActionParams<ShowHoverArgs>,
        ctx: &mut dyn ExecutionContext,
    ) -> PluginActionResult {
        let still_there = ctx
            .window()
            .active_buffer_id()
            .and_then(|buffer_id| self.selected(buffer_id, ctx))
            .is_some_and(|at| at.offset == payload.params.asked_at);
        if !still_there {
            return Ok(PluginActionOutcome::Done);
        }
        let contents = payload.params.contents.clone();
        let asked_at = payload.params.asked_at;
        if let Some(handle) = self.hover_panels.get(&ctx.window_dispatch().window_id()).copied() {
            ctx.window().with_render(handle, move |panel| panel.show(contents, asked_at));
        }
        Ok(PluginActionOutcome::Done)
    }

    /// Where the primary selection is in `buffer_id`, in each shape a request wants it.
    ///
    /// Read once and projected three ways rather than three times: they would otherwise be
    /// three reads of one selection, which is three chances to disagree about where it is.
    fn selected(&self, buffer_id: BufferId, ctx: &mut dyn ExecutionContext) -> Option<Selected> {
        let buffer_arc = ctx.buffers().get(buffer_id)?;
        let window = ctx.window();
        let editor = window.main_ref::<Editor>()?;
        let selection = editor.document.selection().clone();
        let buffer = buffer_arc.read();
        let text = buffer.rope.slice(..);
        let primary = selection.primary();
        let offset = primary.cursor(text);
        Some(Selected {
            offset,
            position: position::char_to_position(text, offset),
            range: position::Range {
                start: position::char_to_position(text, primary.from()),
                end: position::char_to_position(text, primary.to()),
            },
        })
    }

    /// Opens what a server pointed at, in the window that asked.
    ///
    /// The window is named rather than assumed, and a window that has closed simply does not
    /// get the jump — there is nowhere to put it.
    fn on_definition_resolved(
        &mut self,
        resolved: &ResolvedDefinition,
        ctx: &mut dyn KeydoContext,
    ) -> PluginResult {
        let request = ActionRequest::typed_plugin::<OpenFile, _>(OpenFileArgs {
            path: resolved.target.path.clone(),
            position: Some(FilePosition {
                line: resolved.target.line,
                column: Some(resolved.target.column),
            }),
        })?;
        if let Some(invocation) = request.resolve(ctx.action_registry())? {
            ctx.dispatch().dispatch_action_to(resolved.window_id, invocation);
        }
        Ok(())
    }

    /// Asks every server that offers it where the symbol under the cursor is used.
    pub(crate) fn find_references(
        &mut self,
        _payload: &(),
        ctx: &mut dyn ExecutionContext,
    ) -> PluginActionResult {
        let window_id = ctx.window_dispatch().window_id();
        let Some(buffer_id) = ctx.window().active_buffer_id() else {
            return Ok(PluginActionOutcome::Done);
        };
        let Some(at) = self.selected(buffer_id, ctx) else {
            return Ok(PluginActionOutcome::Done);
        };
        let Some(tracked) = self.tracked.get(&buffer_id) else {
            return Ok(PluginActionOutcome::Done);
        };
        let params = serde_json::json!({
            "textDocument": { "uri": tracked.uri },
            "position": at.position,
            // The declaration is one of the places the symbol is, and a list that cannot take
            // you back to it is a worse list.
            "context": { "includeDeclaration": true },
        });
        let dispatch = ctx.dispatch().clone();
        self.ask(ctx, buffer_id, Feature::References, "textDocument/references", params, |_| {
            let dispatch = dispatch.clone();
            Box::new(move |result| {
                let targets = goto::all_targets(&result);
                if targets.is_empty() {
                    dispatch.dispatch_event::<UserNotification>(Notification::error(
                        "No references found",
                    ));
                } else {
                    dispatch.dispatch_event::<ReferencesResolved>(ResolvedReferences {
                        window_id,
                        title: "References".into(),
                        targets,
                    });
                }
            })
        })
    }

    /// Parks an answer and asks the window that wanted it to open the picker.
    ///
    /// Two hops, because neither end can do the other's half: this handler has no window to
    /// launch a pane from, and the pane that shows the list is a window that never asked.
    fn on_references_resolved(
        &mut self,
        resolved: &ResolvedReferences,
        ctx: &mut dyn KeydoContext,
    ) -> PluginResult {
        let batch = self.references.park(ParkedLocations {
            title: resolved.title.clone(),
            targets: resolved.targets.clone(),
        });
        let request =
            ActionRequest::typed_plugin::<references::OpenReferences, _>(picker::BatchArgs {
                batch,
            })?;
        if let Some(invocation) = request.resolve(ctx.action_registry())? {
            ctx.dispatch().dispatch_action_to(resolved.window_id, invocation);
        }
        Ok(())
    }

    /// Launches the floating client that will hold the picker.
    pub(crate) fn open_references(
        &mut self,
        payload: &ParsedActionParams<picker::BatchArgs>,
        ctx: &mut dyn ExecutionContext,
    ) -> PluginActionResult {
        references::spawn_float(ctx, payload.params.batch)
    }

    /// Mounts the picker, in the floating client.
    pub(crate) fn show_references(
        &mut self,
        payload: &ParsedActionParams<picker::BatchArgs>,
        ctx: &mut dyn ExecutionContext,
    ) -> PluginActionResult {
        let Some(parked) = self.references.claim(payload.params.batch) else {
            return Ok(PluginActionOutcome::Done);
        };
        references::mount(ctx, &parked.title, parked.targets);
        Ok(PluginActionOutcome::Done)
    }

    /// Asks every attached server what it can do to the code the selection covers.
    pub(crate) fn code_actions(
        &mut self,
        _payload: &(),
        ctx: &mut dyn ExecutionContext,
    ) -> PluginActionResult {
        let window_id = ctx.window_dispatch().window_id();
        let Some(buffer_id) = ctx.window().active_buffer_id() else {
            return Ok(PluginActionOutcome::Done);
        };
        let Some(at) = self.selected(buffer_id, ctx) else {
            return Ok(PluginActionOutcome::Done);
        };
        let Some(buffer_arc) = ctx.buffers().get(buffer_id) else {
            return Ok(PluginActionOutcome::Done);
        };
        let origin = Origin { buffer_id, epoch: buffer_arc.read().history.mutation_epoch() };
        let Some(tracked) = self.tracked.get(&buffer_id) else {
            return Ok(PluginActionOutcome::Done);
        };
        let uri = tracked.uri.clone();
        let path = tracked.path.clone();
        // The diagnostics the client already holds over that range. A quickfix is a fix *for*
        // one, and the protocol has no other way for the server to know which it should be
        // fixing — so a request sent without them gets the refactors and none of the fixes.
        let params = serde_json::json!({
            "textDocument": { "uri": uri },
            "range": at.range,
            "context": { "diagnostics": self.diagnostics.over(&path, at.range) },
        });
        let dispatch = ctx.dispatch().clone();
        self.ask(
            ctx,
            buffer_id,
            Feature::CodeAction,
            "textDocument/codeAction",
            params,
            |attached| {
                let dispatch = dispatch.clone();
                let offered_by = attached.clone();
                Box::new(move |result| {
                    let offered = code_action::offered_from(&result);
                    if offered.is_empty() {
                        dispatch.dispatch_event::<UserNotification>(Notification::error(
                            "No code actions here",
                        ));
                    } else {
                        dispatch.dispatch_event::<CodeActionsResolved>(ResolvedCodeActions {
                            window_id,
                            attached: offered_by,
                            origin,
                            offered,
                        });
                    }
                })
            },
        )
    }

    /// Parks the offers and asks the window that wanted them to open the picker.
    fn on_code_actions_resolved(
        &mut self,
        resolved: &ResolvedCodeActions,
        ctx: &mut dyn KeydoContext,
    ) -> PluginResult {
        let batch = self.code_actions.park(ParkedActions {
            attached: resolved.attached.clone(),
            origin: resolved.origin,
            offered: resolved.offered.clone(),
        });
        let request =
            ActionRequest::typed_plugin::<code_action::OpenCodeActions, _>(picker::BatchArgs {
                batch,
            })?;
        if let Some(invocation) = request.resolve(ctx.action_registry())? {
            ctx.dispatch().dispatch_action_to(resolved.window_id, invocation);
        }
        Ok(())
    }

    /// Launches the floating client that will hold the picker.
    pub(crate) fn open_code_actions(
        &mut self,
        payload: &ParsedActionParams<picker::BatchArgs>,
        ctx: &mut dyn ExecutionContext,
    ) -> PluginActionResult {
        code_action::spawn_float(ctx, payload.params.batch)
    }

    /// Mounts the picker, in the floating client.
    ///
    /// The titles cross and the edits stay: a row names what it would do, and the doing
    /// happens back here where the answer already is.
    pub(crate) fn show_code_actions(
        &mut self,
        payload: &ParsedActionParams<picker::BatchArgs>,
        ctx: &mut dyn ExecutionContext,
    ) -> PluginActionResult {
        let Some(parked) = self.code_actions.peek(payload.params.batch) else {
            return Ok(PluginActionOutcome::Done);
        };
        let titles = parked.offered.iter().map(|offered| offered.title.clone()).collect();
        code_action::mount(ctx, payload.params.batch, titles);
        Ok(PluginActionOutcome::Done)
    }

    /// Performs the action the picker settled on.
    pub(crate) fn apply_code_action(
        &mut self,
        payload: &ParsedActionParams<code_action::ChoiceArgs>,
        ctx: &mut dyn ExecutionContext,
    ) -> PluginActionResult {
        // Taken, not read: the question has been answered, and the other offers were answers
        // to the same one.
        let Some(mut parked) = self.code_actions.claim(payload.params.batch) else {
            return Ok(PluginActionOutcome::Done);
        };
        if payload.params.index >= parked.offered.len() {
            return Ok(PluginActionOutcome::Done);
        }
        let chosen = parked.offered.swap_remove(payload.params.index);
        tracing::info!("applying code action: {}", chosen.title);
        // The list was asked for without its edits, so most arrive here with nothing to apply
        // and the server is asked for this one — and only this one.
        let Some(edit) = chosen.edit else {
            let resolves = self
                .capabilities
                .get(&parked.attached)
                .is_some_and(|caps| caps.code_action_resolve);
            if !resolves {
                // Nothing to apply, and the server said it does not fill edits in. The same
                // answer `codeAction/resolve` would give, without the round trip.
                return Err(anyhow::anyhow!("{} cannot be applied here", chosen.title));
            }
            return self.resolve_code_action(&parked.attached, parked.origin, chosen, ctx);
        };
        self.apply_workspace_edit(&ResolvedEdit { edit, origin: parked.origin }, ctx)?;
        Ok(PluginActionOutcome::Done)
    }

    /// Asks the server to fill in the edit for the action that was chosen, and applies it when
    /// it comes back.
    fn resolve_code_action(
        &mut self,
        attached: &ServerKey,
        origin: Origin,
        chosen: code_action::Offered,
        ctx: &mut dyn ExecutionContext,
    ) -> PluginActionResult {
        let dispatch = ctx.dispatch().clone();
        let title = chosen.title.clone();
        let server_name = attached.name.clone();
        self.servers.request(
            &attached.name,
            &attached.root,
            "codeAction/resolve",
            chosen.raw,
            Box::new(move |answer| match answer {
                Ok(result) => match code_action::resolved_edit(&result) {
                    Some(edit) => {
                        dispatch.dispatch_event::<code_action::CodeActionResolved>(ResolvedEdit {
                            edit,
                            origin,
                        });
                    }
                    // Resolved to nothing this client can do — an action whose work is a
                    // command to run. Said out loud rather than silently doing nothing, since
                    // the user pressed a key and is waiting for something to happen.
                    None => {
                        dispatch.dispatch_event::<UserNotification>(Notification::error(format!(
                            "{title} cannot be applied here"
                        )));
                    }
                },
                Err(RequestFailed::Cancelled) => {}
                // A server that offers code actions without resolving them answers this, which
                // is it saying the action had no edit to fill in. The same answer as above,
                // rather than a protocol error the user can do nothing with.
                Err(RequestFailed::Server { code: code_action::METHOD_NOT_FOUND, .. }) => {
                    dispatch.dispatch_event::<UserNotification>(Notification::error(format!(
                        "{title} cannot be applied here"
                    )));
                }
                Err(failure) => Self::report_failure(&dispatch, &server_name, &failure),
            }),
        );
        Ok(PluginActionOutcome::Done)
    }

    /// Asks the server what is in this file.
    pub(crate) fn document_symbols(
        &mut self,
        _payload: &(),
        ctx: &mut dyn ExecutionContext,
    ) -> PluginActionResult {
        let window_id = ctx.window_dispatch().window_id();
        let Some(buffer_id) = ctx.window().active_buffer_id() else {
            return Ok(PluginActionOutcome::Done);
        };
        let Some(tracked) = self.tracked.get(&buffer_id) else {
            return Ok(PluginActionOutcome::Done);
        };
        let path = tracked.path.clone();
        let params = serde_json::json!({ "textDocument": { "uri": tracked.uri } });
        let dispatch = ctx.dispatch().clone();
        // The file the answer will be about, so its columns can be converted out of the UTF-16
        // units a server counts in rather than guessed at.
        let buffers = Arc::clone(ctx.buffers());
        self.ask(
            ctx,
            buffer_id,
            Feature::DocumentSymbol,
            "textDocument/documentSymbol",
            params,
            |_| {
                let dispatch = dispatch.clone();
                let buffers = Arc::clone(&buffers);
                let path = path.clone();
                Box::new(move |result| {
                    let Some(buffer) = buffers.get(buffer_id) else {
                        return;
                    };
                    let symbols = {
                        let buffer = buffer.read();
                        symbol::in_document(&result, &path, buffer.rope.slice(..))
                    };
                    if symbols.is_empty() {
                        dispatch.dispatch_event::<UserNotification>(Notification::error(
                            "Nothing in this file the server can name",
                        ));
                    } else {
                        dispatch.dispatch_event::<DocumentSymbolsResolved>(ResolvedSymbols {
                            window_id,
                            symbols,
                        });
                    }
                })
            },
        )
    }

    /// Parks an answer and asks the window that wanted it to open the picker.
    fn on_document_symbols_resolved(
        &mut self,
        resolved: &ResolvedSymbols,
        ctx: &mut dyn KeydoContext,
    ) -> PluginResult {
        let batch = self.document_symbols.park(resolved.symbols.clone());
        let request =
            ActionRequest::typed_plugin::<symbol::OpenDocumentSymbols, _>(picker::BatchArgs {
                batch,
            })?;
        if let Some(invocation) = request.resolve(ctx.action_registry())? {
            ctx.dispatch().dispatch_action_to(resolved.window_id, invocation);
        }
        Ok(())
    }

    /// Launches the floating client that will hold the picker.
    pub(crate) fn open_document_symbols(
        &mut self,
        payload: &ParsedActionParams<picker::BatchArgs>,
        ctx: &mut dyn ExecutionContext,
    ) -> PluginActionResult {
        symbol::spawn_document_float(ctx, payload.params.batch)
    }

    /// Mounts the picker, in the floating client.
    pub(crate) fn show_document_symbols(
        &mut self,
        payload: &ParsedActionParams<picker::BatchArgs>,
        ctx: &mut dyn ExecutionContext,
    ) -> PluginActionResult {
        let Some(symbols) = self.document_symbols.claim(payload.params.batch) else {
            return Ok(PluginActionOutcome::Done);
        };
        symbol::mount_document(ctx, symbols);
        Ok(PluginActionOutcome::Done)
    }

    /// Opens the project search.
    ///
    /// Nothing is asked here and there is no batch to park: a project search has no answer
    /// until there is a query, and the query is typed into a window that does not exist yet.
    pub(crate) fn workspace_symbols(
        &mut self,
        _payload: &(),
        ctx: &mut dyn ExecutionContext,
    ) -> PluginActionResult {
        if !self.any_server_offers(Feature::WorkspaceSymbol) {
            return Err(anyhow::anyhow!(
                "No language server here offers {}",
                Feature::WorkspaceSymbol.label()
            ));
        }
        self.next_search += 1;
        symbol::spawn_workspace_float(ctx, self.next_search)
    }

    /// Mounts the empty project search, in the floating client.
    pub(crate) fn show_workspace_symbols(
        &mut self,
        payload: &ParsedActionParams<picker::BatchArgs>,
        ctx: &mut dyn ExecutionContext,
    ) -> PluginActionResult {
        symbol::mount_workspace(
            ctx,
            payload.params.batch,
            Arc::clone(&self.workspace_symbol_results),
        );
        Ok(PluginActionOutcome::Done)
    }

    /// One project search, sent as the query changes.
    ///
    /// Asked of every running server rather than of a buffer's, because the question is about
    /// the project and the window it was asked from is holding a picker, not a file.
    fn search_workspace_symbols(
        &mut self,
        query: &symbol::Query,
        ctx: &mut dyn KeydoContext,
    ) -> PluginResult {
        let root = ctx.workspace().active_root().clone();
        let servers: Vec<ServerKey> = self
            .capabilities
            .iter()
            .filter(|(_, caps)| Feature::WorkspaceSymbol.offered_by(caps))
            .map(|(attached, _)| attached.clone())
            .collect();
        // A search whose picker has closed took its slot with it, and nothing is left waiting
        // on the questions it had in the air.
        let open = symbol::open_searches(&self.workspace_symbol_results);
        self.in_flight_workspace_symbols.retain(|(batch, _), _| open.contains(batch));
        for attached in servers {
            // This search's query moved on, so the answer to its last one is an answer to a
            // question nobody is asking any more. Only this search's: another open one is
            // still waiting on the question it asked.
            let asking = (query.batch, attached.clone());
            if let Some(previous) = self.in_flight_workspace_symbols.remove(&asking) {
                self.servers.cancel(&attached.name, &attached.root, previous);
            }
            let results = Arc::clone(&self.workspace_symbol_results);
            let dispatch = ctx.dispatch().clone();
            let server_name = attached.name.clone();
            let root = root.clone();
            let (batch, generation) = (query.batch, query.generation);
            let params = serde_json::json!({ "query": query.text });
            let id = self.servers.request(
                &attached.name,
                &attached.root,
                "workspace/symbol",
                params,
                Box::new(move |answer| {
                    let result = match answer {
                        Ok(result) => result,
                        Err(RequestFailed::Cancelled) => return,
                        Err(failure) => {
                            return Self::report_failure(&dispatch, &server_name, &failure);
                        }
                    };
                    // Nothing if the picker has closed or has typed past this query: a
                    // cancel is best-effort, and an answer to a query the user deleted
                    // appearing under the one they are typing is worse than no answer.
                    let Some(injector) = symbol::injector_for(&results, batch, generation) else {
                        return;
                    };
                    for found in symbol::relative_to(&root, symbol::in_workspace(&result)) {
                        injector.push(found);
                    }
                }),
            );
            let Some(id) = id else { continue };
            self.in_flight_workspace_symbols.insert(asking, id);
        }
        Ok(())
    }

    /// Tells the user a request failed, in the words the failure deserves.
    ///
    /// A server that answers "not now" — `ContentModified`, `ServerCancelled` — is not broken;
    /// it is busy, which rust-analyzer is throughout the minute it spends indexing and which is
    /// exactly when a key is most likely to be pressed. Reporting that as an error reads as the
    /// feature being broken, so it is a warning that says what is actually happening. The
    /// diagnostics pull re-asks on its own; a keypress has nobody to re-ask for, so the honest
    /// thing is to say so and let the user press again.
    fn report_failure(dispatch: &DispatchBus, server: &str, failure: &RequestFailed) {
        let notification = if failure.worth_asking_again() {
            Notification::warning(format!("{server} is still busy — try again in a moment"))
        } else {
            Notification::error(failure.to_string())
        };
        dispatch.dispatch_event::<UserNotification>(notification);
    }

    /// Whether any running server offers `feature`, for the questions that are about the
    /// project rather than about a buffer.
    fn any_server_offers(&self, feature: Feature) -> bool {
        self.capabilities.values().any(|caps| feature.offered_by(caps))
    }

    /// Whether `attached` said it does `feature`. A server still starting has said nothing
    /// yet, which is not the same as saying no — but it cannot answer either.
    fn offers(&self, attached: &ServerKey, feature: Feature) -> bool {
        self.capabilities.get(attached).is_some_and(|caps| feature.offered_by(caps))
    }

    /// Opens the rename prompt over the symbol under the cursor.
    ///
    /// Nothing is sent yet: there is no question until a name is typed. The prompt starts
    /// holding the name the symbol has now, read from the buffer rather than asked of the
    /// server, so it appears in the same frame as the keypress.
    pub(crate) fn rename(
        &mut self,
        _payload: &(),
        ctx: &mut dyn ExecutionContext,
    ) -> PluginActionResult {
        let Some(buffer_id) = ctx.window().active_buffer_id() else {
            return Ok(PluginActionOutcome::Done);
        };
        let Some(at) = self.selected(buffer_id, ctx) else {
            return Ok(PluginActionOutcome::Done);
        };
        // No server holds this buffer, so there is nobody to refuse: the same silence every
        // other feature answers with.
        let Some(tracked) = self.tracked.get(&buffer_id) else {
            return Ok(PluginActionOutcome::Done);
        };
        let uri = tracked.uri.clone();
        let servers: Vec<ServerKey> = tracked.servers.clone();
        if !servers.iter().any(|attached| self.offers(attached, Feature::Rename)) {
            return Err(anyhow::anyhow!(
                "No language server here offers {}",
                Feature::Rename.label()
            ));
        }

        let current = match ctx.buffers().get(buffer_id) {
            Some(buffer_arc) => rename::word_at(buffer_arc.read().rope.slice(..), at.offset),
            None => String::new(),
        };

        rename::open(ctx, buffer_id, uri, at.position, current)?;
        Ok(PluginActionOutcome::Done)
    }

    /// Asks the server to work out the rename. One server: two of them renaming the same
    /// symbol would produce two overlapping sets of edits over the same files.
    fn on_rename_requested(
        &mut self,
        request: &RenameRequest,
        ctx: &mut dyn KeydoContext,
    ) -> PluginResult {
        let Some(buffer_arc) = ctx.buffers().get(request.buffer_id) else {
            return Ok(());
        };
        let origin = Origin {
            buffer_id: request.buffer_id,
            epoch: buffer_arc.read().history.mutation_epoch(),
        };
        let Some(tracked) = self.tracked.get(&request.buffer_id) else {
            return Ok(());
        };
        let servers: Vec<ServerKey> = tracked.servers.clone();
        let Some(attached) =
            servers.into_iter().find(|attached| self.offers(attached, Feature::Rename))
        else {
            return Ok(());
        };
        let dispatch = ctx.dispatch().clone();
        let params = serde_json::json!({
            "textDocument": { "uri": request.uri },
            "position": { "line": request.position.line, "character": request.position.character },
            "newName": request.new_name,
        });
        let server_name = attached.name.clone();
        self.servers.request(
            &attached.name,
            &attached.root,
            "textDocument/rename",
            params,
            Box::new(move |answer| match answer {
                Ok(result) => match workspace::WorkspaceEdit::from_wire(&result) {
                    Ok(edit) if edit.is_empty() => {
                        dispatch.dispatch_event::<UserNotification>(Notification::error(
                            "Nothing to rename here",
                        ));
                    }
                    Ok(edit) => {
                        dispatch.dispatch_event::<RenameResolved>(ResolvedEdit { edit, origin });
                    }
                    Err(refused) => {
                        dispatch.dispatch_event::<UserNotification>(Notification::error(
                            refused.to_string(),
                        ));
                    }
                },
                Err(RequestFailed::Cancelled) => {}
                Err(failure) => Self::report_failure(&dispatch, &server_name, &failure),
            }),
        );
        Ok(())
    }

    /// Lets go of a closed window's panel.
    fn on_window_closed(&mut self, window_id: &WindowId) -> PluginResult {
        self.hover_panels.remove(window_id);
        Ok(())
    }

    /// Lets go of a server that has gone, and starts the loading animation if a server that is
    /// still here needs one.
    ///
    /// A session dropping out of the shared map is the only word the editor gets that a server
    /// has stopped, and this is dispatched on exactly that transition.
    fn on_status_changed(&mut self, _payload: &(), ctx: &mut dyn KeydoContext) -> PluginResult {
        let gone: Vec<ServerKey> = self
            .capabilities
            .keys()
            .filter(|attached| !status::shared().is_running(attached))
            .cloned()
            .collect();
        for attached in gone {
            tracing::debug!(server = %attached.name, "no longer running; forgetting what it said");
            self.forget(&attached);
        }
        loading::start_ticking(ctx.dispatch(), &self.ticking);
        Ok(())
    }

    /// Puts the loading indicator in each window as it opens. A floating widget belongs to a
    /// window, so there is one per window rather than one for the editor.
    fn on_window_opened(
        &mut self,
        window_id: &WindowId,
        ctx: &mut dyn ExecutionContext,
    ) -> PluginResult {
        // Nothing is registered against it: it draws from the shared server states, and the
        // frames come from a repaint on a timer rather than from an event it handles.
        ctx.window().add_floating_render_only(LoadingWidget::new(), 240);

        let hover = ctx.window().add_floating_render_only(HoverPanel::new(), 245);
        self.hover_panels.insert(*window_id, hover);
        Ok(())
    }

    /// Every buffer holding this file. The same file can be open more than once — a split, or
    /// a picker preview left behind — and a diagnostic belongs in all of them.
    fn buffers_for_path(&self, path: &Path) -> Vec<BufferId> {
        self.tracked.iter().filter(|(_, tracked)| tracked.path == path).map(|(id, _)| *id).collect()
    }
}

/// How many diagnostics of each severity the focused buffer holds. Zeroed rather than `None`
/// when a buffer has a server but nothing wrong with it — "no errors" is an answer.
pub fn diagnostic_counts(ctx: &ViewContext<'_>) -> Counts {
    status::counts_for(ctx)
}

impl Plugin for LspPlugin {
    type Requires = keydo_core::requires![];

    fn setup(&mut self, registrar: &mut PluginRegistrar<'_, Self>) -> PluginResult {
        self.config = Config::load()?;
        registrar.on_window::<WindowOpened>().call(Self::on_window_opened);
        registrar.on::<WindowClosed>().call(Self::on_window_closed);
        registrar.on::<ServerStatusChanged>().call(Self::on_status_changed);
        registrar.on::<ServerCapabilities>().call(Self::on_server_capabilities);
        registrar.on::<RequestSettled>().call(Self::on_request_settled);
        registrar.on::<DefinitionResolved>().call(Self::on_definition_resolved);
        registrar.on::<ReferencesResolved>().call(Self::on_references_resolved);
        registrar.on::<CodeActionsResolved>().call(Self::on_code_actions_resolved);
        registrar.on::<DocumentSymbolsResolved>().call(Self::on_document_symbols_resolved);
        registrar.on::<symbol::WorkspaceSymbolQuery>().call(Self::search_workspace_symbols);
        // The edit that comes back from resolving is applied the same way a rename's is.
        registrar.on::<code_action::CodeActionResolved>().call(Self::apply_workspace_edit);
        registrar.on::<HoverResolved>().call(Self::on_hover_resolved);
        registrar.on::<FormattingResolved>().call(Self::on_formatting_resolved);
        registrar.on::<DiagnosticsReported>().call(Self::on_diagnostics_reported);
        registrar.on::<DiagnosticsStale>().call(Self::on_diagnostics_stale);
        registrar.on::<EditorIdle>().call(Self::on_idle);
        registrar.on::<RenameRequested>().call(Self::on_rename_requested);
        registrar.on::<RenameResolved>().call(Self::apply_workspace_edit);
        registrar.on::<OpenedBuffer>().call(Self::on_buffer_opened);
        registrar.on::<ClosedBuffer>().call(Self::on_buffer_closed);
        registrar.on::<EditedBuffer>().call(Self::on_buffer_edited);
        registrar.on::<SavedBuffer>().call(Self::on_buffer_saved);
        registrar.on::<RefreshedBuffer>().call(Self::on_buffer_refreshed);
        registrar.on::<DiagnosticsPublished>().call(Self::on_diagnostics_published);
        registrar.register_decoration(DiagnosticDecorationProvider);
        registrar.register_gutter(DiagnosticGutter);

        // The rename prompt's own keys. They belong here rather than in a keymap that binds
        // this plugin's actions, because the mode they are scoped to is this plugin's: nothing
        // else can be in it, and nothing else should have to know it exists.
        let layer = registrar.keymaps_mut().push_layer(LayerId::new("keydo_lsp.defaults"), 0);
        layer.bind::<rename::RenameMode>().action::<rename::CommitRename>().keys("Enter");
        layer.bind::<rename::RenameMode>().action::<rename::CancelRename>().keys("Esc");

        // The references picker's own keys, scoped to its mode for the same reason.
        layer
            .bind::<references::ReferencesMode>()
            .action::<references::OpenReferenceSelection>()
            .keys("Enter");
        layer
            .bind::<references::ReferencesMode>()
            .action::<references::NextReference>()
            .keys("Down");
        layer.bind::<references::ReferencesMode>().action::<references::PrevReference>().keys("Up");
        layer
            .bind::<references::ReferencesMode>()
            .action::<references::CancelReferences>()
            .keys("Esc");

        // The symbols picker's, likewise. One mode serves both searches: the rows are the
        // same thing, found two ways.
        layer.bind::<symbol::SymbolsMode>().action::<symbol::OpenSymbolSelection>().keys("Enter");
        layer.bind::<symbol::SymbolsMode>().action::<symbol::NextSymbol>().keys("Down");
        layer.bind::<symbol::SymbolsMode>().action::<symbol::PrevSymbol>().keys("Up");
        layer.bind::<symbol::SymbolsMode>().action::<symbol::CancelSymbols>().keys("Esc");

        // The code actions picker's, likewise.
        layer
            .bind::<code_action::CodeActionsMode>()
            .action::<code_action::ApplyCodeActionSelection>()
            .keys("Enter");
        layer
            .bind::<code_action::CodeActionsMode>()
            .action::<code_action::NextCodeAction>()
            .keys("Down");
        layer
            .bind::<code_action::CodeActionsMode>()
            .action::<code_action::PrevCodeAction>()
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
    use keydo_core::buffer::core::Buffer;
    use keydo_core::buffer::core::FileLoad;
    use ropey::Rope;
    use tokio::sync::mpsc::UnboundedReceiver;

    use super::*;
    use crate::server::Outbound;

    fn key(name: &str) -> ServerKey {
        ServerKey { name: name.into(), root: PathBuf::from("/work") }
    }

    /// Tracks `path` in `buffer_id` against `servers`, the way a `didOpen` would have.
    fn track(plugin: &mut LspPlugin, buffer_id: BufferId, path: &str, servers: Vec<ServerKey>) {
        let path = PathBuf::from(path);
        plugin.tracked.insert(
            buffer_id,
            Tracked { uri: uri::from_path(&path), path, language_id: "rust".into(), servers },
        );
    }

    /// Everything the editor has sent a server so far.
    fn sent(received: &mut UnboundedReceiver<Outbound>) -> Vec<Outbound> {
        let mut out = Vec::new();
        while let Ok(outbound) = received.try_recv() {
            out.push(outbound);
        }
        out
    }

    fn notices(received: &mut UnboundedReceiver<Outbound>) -> Vec<Notice> {
        sent(received)
            .into_iter()
            .filter_map(|outbound| match outbound {
                Outbound::Notice(notice) => Some(notice),
                _ => None,
            })
            .collect()
    }

    /// A file can be open in two places — a split, or a picker preview left behind — and a
    /// diagnostic belongs in all of them.
    #[test]
    fn every_buffer_holding_a_file_is_found() {
        let mut plugin = LspPlugin::default();
        track(&mut plugin, 1, "/work/a.rs", vec![key("rust-analyzer")]);
        track(&mut plugin, 2, "/work/a.rs", vec![key("rust-analyzer")]);
        track(&mut plugin, 3, "/work/b.rs", vec![key("rust-analyzer")]);

        let mut found = plugin.buffers_for_path(Path::new("/work/a.rs"));
        found.sort_unstable();
        assert_eq!(found, [1, 2]);
        assert_eq!(plugin.buffers_for_path(Path::new("/work/c.rs")), Vec::<BufferId>::new());
    }

    /// A file open in two places is still open after one of them goes, and a server told a
    /// document closed drops its diagnostics for it.
    #[test]
    fn a_file_is_closed_once_the_last_buffer_holding_it_goes() {
        let mut plugin = LspPlugin::default();
        let mut received = plugin.servers.connect("rust-analyzer", Path::new("/work"));
        track(&mut plugin, 1, "/work/a.rs", vec![key("rust-analyzer")]);
        track(&mut plugin, 2, "/work/a.rs", vec![key("rust-analyzer")]);

        plugin.on_buffer_closed(&1).expect("closes");
        assert!(notices(&mut received).is_empty(), "the other buffer still holds the file");

        plugin.on_buffer_closed(&2).expect("closes");
        assert_eq!(
            notices(&mut received),
            [Notice::DidClose { uri: uri::from_path(Path::new("/work/a.rs")) }]
        );
    }

    /// A server with nothing open is a process holding a whole project's analysis for nobody.
    #[test]
    fn the_last_document_closing_winds_the_server_down() {
        let mut plugin = LspPlugin::default();
        let mut received = plugin.servers.connect("rust-analyzer", Path::new("/work"));
        plugin.capabilities.insert(key("rust-analyzer"), Capabilities::default());
        plugin.in_flight.insert((key("rust-analyzer"), Feature::Hover), 7);
        track(&mut plugin, 1, "/work/a.rs", vec![key("rust-analyzer")]);
        track(&mut plugin, 2, "/work/b.rs", vec![key("rust-analyzer")]);

        plugin.on_buffer_closed(&1).expect("closes");
        assert!(plugin.servers.is_running("rust-analyzer", Path::new("/work")), "b.rs is open");
        assert!(plugin.capabilities.contains_key(&key("rust-analyzer")));

        plugin.on_buffer_closed(&2).expect("closes");
        assert!(!plugin.servers.is_running("rust-analyzer", Path::new("/work")));
        assert!(plugin.capabilities.is_empty(), "a server that is gone offers nothing");
        assert!(plugin.in_flight.is_empty(), "nothing is waiting on a connection that has gone");
        assert!(matches!(sent(&mut received).last(), Some(Outbound::Shutdown)));
    }

    /// A buffer whose file moved out from under it would write to the old path on the next
    /// save, and to a server a document is its URI — so both ends have to be told.
    #[test]
    fn a_renamed_file_is_repointed_and_reopened() {
        let buffers = Arc::new(BufferStore::new());
        let buffer = Buffer::from_rope_with_source(
            BufferSource::File { path: PathBuf::from("/work/foo.rs"), load: FileLoad::Complete },
            Rope::from_str("fn main() {}\n"),
            None,
        );
        let buffer_id = buffer.id;
        let handle = buffers.insert(buffer);

        let mut plugin = LspPlugin::default();
        let mut received = plugin.servers.connect("rust-analyzer", Path::new("/work"));
        track(&mut plugin, buffer_id, "/work/foo.rs", vec![key("rust-analyzer")]);

        plugin.retarget_buffers(Path::new("/work/foo.rs"), Path::new("/work/bar.rs"), &buffers);

        let tracked = plugin.tracked.get(&buffer_id).expect("still tracked");
        assert_eq!(tracked.path, PathBuf::from("/work/bar.rs"));
        assert_eq!(tracked.uri, uri::from_path(Path::new("/work/bar.rs")));
        let buffer = buffers.get_from_handle(&handle);
        assert!(matches!(
            &buffer.read().source,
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
}
