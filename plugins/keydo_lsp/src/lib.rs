//! Language server support: diagnostics, hover, goto definition, find references, code
//! actions, rename, formatting, and symbol search over a file or the project.
//!
//! Every feature is a pair — an action that asks and a handler that takes what comes back.
//! Nothing blocks: a request leaves on the server's task and its reply lands there too, with
//! no window and no `&mut self` to work with, so it dispatches an event that the handler picks
//! up on the editor loop.
//!
//! Results that describe positions are stored as marks, so they keep pointing at the right
//! text as the buffer is edited; nothing is mapped forward by hand.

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
use std::collections::HashSet;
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
use serde_json::json;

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
use crate::config::ServerConfig;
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
    /// The same file as `uri`, decoded: diagnostics arrive keyed by path.
    path: PathBuf,
    language_id: String,
    servers: Vec<ServerKey>,
}

/// A list of places waiting to be chosen from. Find references and a multi-target goto both
/// park one; `title` is what tells them apart.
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
    /// The cursor in LSP coordinates: 0-based line, column in UTF-16 code units.
    position: position::Position,
    /// The whole selection, which is what a code action is asked about.
    range: position::Range,
}

/// What one feature does with one server's answer. Built per server, because an answer may need
/// to name the server that gave it.
type OnResult = Box<dyn FnOnce(Value) + Send>;

/// A server finished with a question — answered it, or refused it.
struct RequestSettled;

impl KeydoEvent for RequestSettled {
    type Scope = Global;
    type Payload = SettledRequest;
}

struct SettledRequest {
    attached: ServerKey,
    feature: Feature,
    /// Which request settled. An answer reaches the editor loop as an event, so by the time it
    /// is handled the user may have asked again and the slot may already hold a newer id —
    /// which this session must not clear, or nothing will cancel it.
    id: i64,
}

#[derive(Default)]
pub struct LspPlugin {
    config: Config,
    servers: Servers,
    tracked: HashMap<BufferId, Tracked>,
    diagnostics: diagnostic::Tracker,
    /// The request id each server is still working on, per feature, so a second question
    /// supersedes the first rather than racing it.
    in_flight: HashMap<(ServerKey, Feature), i64>,
    /// The same for project searches, keyed by the search too: two can be open at once, and
    /// neither supersedes the other's questions.
    in_flight_workspace_symbols: HashMap<(u64, ServerKey), i64>,
    references: Parked<ParkedLocations>,
    /// Peeked rather than claimed when the picker opens: a row names its action instead of
    /// carrying it, so the offers must still be here when one is chosen.
    code_actions: Parked<ParkedActions>,
    document_symbols: Parked<Vec<symbol::Symbol>>,
    /// Where the open project searches put their results: set by a picker as its query
    /// changes, read by whatever answers, which is how an answer reaches a window that did
    /// not exist when the question was framed.
    workspace_symbol_results: symbol::Results,
    /// Numbers the next project search, so two open ones can be told apart.
    next_search: u64,
    /// One entry per open window, which also makes this the plugin's record of which
    /// windows exist; read it through [`LspPlugin::windows`] rather than for its keys.
    hover_panels: HashMap<WindowId, RenderHandle<HoverPanel>>,
    /// What each running server said it can do, so a feature it never offered is reported as
    /// that rather than sent and failed.
    capabilities: HashMap<ServerKey, Capabilities>,
    /// The servers that have reported themselves ready, so becoming ready is noticed once
    /// rather than on every status change afterwards.
    ready: HashSet<ServerKey>,
    /// Whether the loading animation is already running: one ticker drives every window's
    /// panel.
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
            // The client's text is the server's truth for a URI, so announcing a picker
            // preview's first few hundred lines would replace its view of the whole file.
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

        let configured: Vec<(String, ServerConfig)> = self
            .config
            .servers_for(&language_id)
            .into_iter()
            .map(|(name, server)| (name.to_string(), server.clone()))
            .collect();
        if configured.is_empty() {
            return Ok(());
        }

        // Servers report diagnostics against their own canonical path, so a buffer opened
        // through a symlink would never match what comes back.
        let path = path.canonicalize().unwrap_or(path);
        // A second view of a file the servers already hold — a split, or a window replacing a
        // closed one — must not be announced twice; only the tracking is refreshed.
        let already_open = !self.buffers_for_path(&path).is_empty();

        let editor_root = ctx.workspace().active_root().clone();
        let uri = uri::from_path(&path);
        let mut started = Vec::new();
        for (name, server) in configured {
            let attached = ServerKey { name, root: server.root_for(&path, &editor_root) };
            match self.servers.ensure_started(&attached, &server, ctx.dispatch()) {
                Ok(true) => {
                    tracing::info!(
                        server = %attached.name,
                        root = %attached.root.display(),
                        "starting language server"
                    );
                    self.reannounce(&attached, ctx.buffers());
                }
                Ok(false) => {}
                Err(err) => {
                    tracing::error!(server = %attached.name, "could not start: {err}");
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
                        text: text.clone(),
                    },
                );
            }
            started.push(attached);
        }
        if started.is_empty() {
            return Ok(());
        }

        // Nothing would prompt a fresh publish for a document the servers already hold, so a
        // file they have already diagnosed gets what they last said now.
        for (provider, diagnostics) in self.diagnostics.stored(&path) {
            diagnostic::apply(&mut buffer_arc.write(), provider, diagnostics);
        }

        self.tracked.insert(*buffer_id, Tracked { uri, path, language_id, servers: started });
        // A server that answers diagnostics on request says nothing until asked, so a file
        // just opened would sit undiagnosed until its first keystroke.
        self.diagnostics.due(*buffer_id);
        Ok(())
    }

    /// Tells the servers a file is gone once the last buffer holding it closes — a server told a
    /// document closed drops its diagnostics for it.
    fn on_buffer_closed(&mut self, buffer_id: &BufferId) -> PluginResult {
        let Some(closed) = self.tracked.remove(buffer_id) else {
            return Ok(());
        };
        if !self.buffers_for_path(&closed.path).is_empty() {
            return Ok(());
        }

        self.diagnostics.forget_file(&closed.path);
        for attached in &closed.servers {
            self.servers.notify(attached, Notice::DidClose { uri: closed.uri.clone() });
            // A server with nothing open is holding a whole project's analysis for nobody.
            if !self.tracked.values().any(|tracked| tracked.servers.contains(attached)) {
                tracing::info!(server = %attached.name, "last document closed; winding down");
                self.servers.shutdown(attached);
                self.forget(attached);
            }
        }
        Ok(())
    }

    /// Drops everything held on behalf of a server that is no longer there.
    ///
    /// Its capabilities most of all: while those remain, `offers` keeps saying yes and every
    /// request goes out over a connection that is gone.
    fn forget(&mut self, attached: &ServerKey) {
        self.capabilities.remove(attached);
        self.ready.remove(attached);
        self.diagnostics.forget_comparisons(attached);
        self.in_flight.retain(|(server, _), _| server != attached);
        self.in_flight_workspace_symbols.retain(|(_, server), _| server != attached);
    }

    /// Tells a server that has just started about the documents that were already open.
    ///
    /// A restarted server has an empty document map, so every file open before it restarted
    /// is a URI it has never heard of — and every later change, hover and goto names one.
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
            self.servers.notify(attached, notice);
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
            self.servers.notify(&attached, notice.clone());
        }
        self.diagnostics.due(edit.buffer_id);
        Ok(())
    }

    /// Tells the servers what a buffer now holds after it was reloaded from disk.
    ///
    /// A refresh replaces the rope wholesale and clears every mark, so without this every
    /// position the server reports is computed against text that is no longer there.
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
            self.servers.notify(&attached, notice.clone());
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
            self.servers.notify(&attached, Notice::DidSave { uri: uri.clone() });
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
    /// At most one question per server per feature is in flight: a second supersedes the
    /// first, because two answers to one question is two jumps, or two pickers over each
    /// other.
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
        // A server that offers the feature but has no connection left to carry it — named, so
        // the error is not "nobody here does that".
        let mut unreachable = None;
        for attached in servers {
            if !self.offers(&attached, feature) {
                continue;
            }
            let key = (attached.clone(), feature);
            if let Some(previous) = self.in_flight.remove(&key) {
                self.servers.cancel(&attached, previous);
            }
            let take = answer(&attached);
            let dispatch = bus.clone();
            let settled = attached.clone();
            let server_name = attached.name.clone();
            let asked_id = self.servers.next_request_id();
            let sent = self.servers.request(
                &attached,
                asked_id,
                method,
                params.clone(),
                Box::new(move |reply| {
                    match reply {
                        Ok(result) => take(result),
                        // A superseded question is not a failure: the user asked again, and
                        // whoever cancelled it already took its id.
                        Err(RequestFailed::Cancelled) => return,
                        Err(failure) => Self::report_failure(&dispatch, &server_name, &failure),
                    }
                    dispatch.dispatch_event::<RequestSettled>(SettledRequest {
                        attached: settled,
                        feature,
                        id: asked_id,
                    });
                }),
            );
            // Not sent means the connection was gone: nothing was asked, and nothing will
            // answer — so this must not count as having asked.
            if !sent {
                unreachable = Some(attached.name);
                continue;
            }
            self.in_flight.insert(key, asked_id);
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
    /// server has already finished with — but only if it is still the question in flight.
    fn on_request_settled(&mut self, settled: &SettledRequest) -> PluginResult {
        let key = (settled.attached.clone(), settled.feature);
        if self.in_flight.get(&key) == Some(&settled.id) {
            self.in_flight.remove(&key);
        }
        Ok(())
    }

    /// Asks every attached server that offers it where the symbol under the cursor is defined.
    ///
    /// The window is captured here and travels with the request: the answer arrives on the
    /// server's task, which has no window of its own to jump in.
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
        let params = json!({
            "textDocument": { "uri": tracked.uri },
            "position": at.position,
        });
        let dispatch = ctx.dispatch().clone();
        self.ask(ctx, buffer_id, Feature::Definition, "textDocument/definition", params, |_| {
            let dispatch = dispatch.clone();
            Box::new(move |result| {
                let mut targets = goto::all_targets(&result);
                // One answer is not a list, and more than one — a trait method, a macro, an
                // item behind two cfgs — is a real answer that must not be narrowed to its
                // first without asking.
                match targets.len() {
                    0 => dispatch.dispatch_event::<UserNotification>(Notification::error(
                        "No definition found",
                    )),
                    1 => dispatch.dispatch_event::<DefinitionResolved>(ResolvedDefinition {
                        window_id,
                        target: targets.remove(0),
                    }),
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
        let dispatch = ctx.dispatch().clone();
        // One formatter: two servers both reformatting the same file would fight.
        let Some(attached) = tracked
            .servers
            .iter()
            .find(|attached| self.offers(attached, Feature::Formatting))
            .cloned()
        else {
            return Err(anyhow::anyhow!(
                "No language server here offers {}",
                Feature::Formatting.label()
            ));
        };
        let params = json!({
            "textDocument": { "uri": uri },
            "options": { "tabSize": indent_width, "insertSpaces": insert_spaces },
        });
        let server_name = attached.name.clone();
        let id = self.servers.next_request_id();
        self.servers.request(
            &attached,
            id,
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
        let params = json!({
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

    /// Hands a hover answer to the window that asked for it.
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

    /// Where the primary selection is in `buffer_id`, in each shape a request wants it. Read
    /// once and projected, so the three cannot disagree about where the cursor is.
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
        let params = json!({
            "textDocument": { "uri": tracked.uri },
            "position": at.position,
            // The declaration is one of the places the symbol is.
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
    /// Two hops: this handler has no window to launch a pane from, and the pane that ends up
    /// showing the list is a window that never asked.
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
        // A quickfix is a fix *for* a diagnostic and the protocol has no other way to say
        // which, so a request sent without them gets the refactors and none of the fixes.
        let params = json!({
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

    /// Mounts the picker, in the floating client. Only the titles cross: the edits stay
    /// parked here, where applying one happens.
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
        // Taken, not peeked: the question has been answered.
        let Some(mut parked) = self.code_actions.claim(payload.params.batch) else {
            return Ok(PluginActionOutcome::Done);
        };
        if payload.params.index >= parked.offered.len() {
            return Ok(PluginActionOutcome::Done);
        }
        let chosen = parked.offered.swap_remove(payload.params.index);
        tracing::info!("applying code action: {}", chosen.title);
        // The list was asked for without its edits, so most arrive with nothing to apply and
        // the server is asked to fill in this one — and only this one.
        let Some(edit) = chosen.edit else {
            let resolves = self
                .capabilities
                .get(&parked.attached)
                .is_some_and(|caps| caps.code_action_resolve);
            if !resolves {
                // The same answer `codeAction/resolve` would give, without the round trip.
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
        let id = self.servers.next_request_id();
        self.servers.request(
            attached,
            id,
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
                    // An action whose work is a command to run, not an edit. Said out loud:
                    // the user pressed a key and is waiting for something to happen.
                    None => {
                        dispatch.dispatch_event::<UserNotification>(Notification::error(format!(
                            "{title} cannot be applied here"
                        )));
                    }
                },
                Err(RequestFailed::Cancelled) => {}
                // A server that offers code actions without resolving them answers
                // method-not-found, which is it saying the action had no edit to fill in.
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
        let params = json!({ "textDocument": { "uri": tracked.uri } });
        let dispatch = ctx.dispatch().clone();
        // The file the answer will be about: its columns arrive as UTF-16 code units, and
        // converting them needs the text.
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
    /// Nothing is asked and nothing parked: a project search has no answer until there is a
    /// query, and the query is typed into a window that does not exist yet.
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
    /// Asked of every running server rather than of a buffer's: the question is about the
    /// project, and the window it came from is holding a picker rather than a file.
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
        // A closed picker took its slot with it; nothing is left waiting on its questions.
        let open = symbol::open_searches(&self.workspace_symbol_results);
        self.in_flight_workspace_symbols.retain(|(batch, _), _| open.contains(batch));
        for attached in servers {
            // This search's query moved on. Only this search's: another open one is still
            // waiting on the question it asked.
            let asking = (query.batch, attached.clone());
            if let Some(previous) = self.in_flight_workspace_symbols.remove(&asking) {
                self.servers.cancel(&attached, previous);
            }
            let results = Arc::clone(&self.workspace_symbol_results);
            let dispatch = ctx.dispatch().clone();
            let server_name = attached.name.clone();
            let root = root.clone();
            let (batch, generation) = (query.batch, query.generation);
            let params = json!({ "query": query.text });
            let asked_id = self.servers.next_request_id();
            let sent = self.servers.request(
                &attached,
                asked_id,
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
                    // A cancel is best-effort, so drop an answer whose picker has closed or
                    // has typed past this query.
                    let Some(injector) = symbol::injector_for(&results, batch, generation) else {
                        return;
                    };
                    for found in symbol::relative_to(&root, symbol::in_workspace(&result)) {
                        injector.push(found);
                    }
                }),
            );
            if !sent {
                continue;
            }
            let id = asked_id;
            self.in_flight_workspace_symbols.insert(asking, id);
        }
        Ok(())
    }

    /// Tells the user a request failed, in the words the failure deserves.
    ///
    /// `ContentModified` and `ServerCancelled` mean "not now", not "broken" — which is what
    /// rust-analyzer answers throughout the minute it spends indexing, exactly when a key is
    /// most likely to be pressed. Nothing re-asks for a keypress, so those are a warning to
    /// try again rather than an error.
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
    /// Nothing is sent yet: there is no question until a name is typed. The prompt is seeded
    /// from the buffer rather than from the server, so it appears in the frame the key was
    /// pressed in.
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
        let Some(tracked) = self.tracked.get(&buffer_id) else {
            return Ok(PluginActionOutcome::Done);
        };
        let uri = tracked.uri.clone();
        if !tracked.servers.iter().any(|attached| self.offers(attached, Feature::Rename)) {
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
        let Some(attached) =
            tracked.servers.iter().find(|attached| self.offers(attached, Feature::Rename)).cloned()
        else {
            return Ok(());
        };
        let dispatch = ctx.dispatch().clone();
        let params = json!({
            "textDocument": { "uri": request.uri },
            "position": { "line": request.position.line, "character": request.position.character },
            "newName": request.new_name,
        });
        let server_name = attached.name.clone();
        let id = self.servers.next_request_id();
        self.servers.request(
            &attached,
            id,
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

    /// Lets go of servers that have gone, and starts the loading animation if one still here
    /// needs it. A session dropping out of the shared map is the only word the editor gets
    /// that a server stopped.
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
        // A server refuses everything while it indexes, and nothing retries those refusals.
        // Becoming ready is the moment to ask again, and the only one that arrives on its own.
        let ready: Vec<ServerKey> = self
            .capabilities
            .keys()
            .filter(|attached| {
                status::shared().state_of(attached) == Some(status::State::Ready)
                    && !self.ready.contains(*attached)
            })
            .cloned()
            .collect();
        for attached in ready {
            tracing::debug!(server = %attached.name, "ready; asking again about what it holds");
            self.ready.insert(attached.clone());
            self.ask_again(&attached);
        }
        loading::start_ticking(ctx.dispatch(), &self.ticking);
        Ok(())
    }

    /// Puts this window's loading indicator and hover panel in place. A floating widget
    /// belongs to a window, so there is one of each per window rather than one per editor.
    fn on_window_opened(
        &mut self,
        window_id: &WindowId,
        ctx: &mut dyn ExecutionContext,
    ) -> PluginResult {
        // Render-only: it draws from the shared server states, and its frames come from a
        // repaint on a timer rather than from an event it handles.
        ctx.window().add_floating_render_only(LoadingWidget::new(), 240);

        let hover = ctx.window().add_floating_render_only(HoverPanel::new(), 245);
        self.hover_panels.insert(*window_id, hover);
        Ok(())
    }

    /// The windows this plugin is loaded into.
    pub(crate) fn windows(&self) -> impl Iterator<Item = WindowId> + '_ {
        self.hover_panels.keys().copied()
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

        registrar.on::<OpenedBuffer>().call(Self::on_buffer_opened);
        registrar.on::<ClosedBuffer>().call(Self::on_buffer_closed);
        registrar.on::<EditedBuffer>().call(Self::on_buffer_edited);
        registrar.on::<SavedBuffer>().call(Self::on_buffer_saved);
        registrar.on::<RefreshedBuffer>().call(Self::on_buffer_refreshed);

        registrar.on::<ServerStatusChanged>().call(Self::on_status_changed);
        registrar.on::<ServerCapabilities>().call(Self::on_server_capabilities);
        registrar.on::<RequestSettled>().call(Self::on_request_settled);

        registrar.on::<HoverResolved>().call(Self::on_hover_resolved);
        registrar.on::<DefinitionResolved>().call(Self::on_definition_resolved);
        registrar.on::<ReferencesResolved>().call(Self::on_references_resolved);
        registrar.on::<FormattingResolved>().call(Self::on_formatting_resolved);
        registrar.on::<CodeActionsResolved>().call(Self::on_code_actions_resolved);
        registrar.on::<code_action::CodeActionResolved>().call(Self::apply_workspace_edit);
        registrar.on::<RenameRequested>().call(Self::on_rename_requested);
        registrar.on::<RenameResolved>().call(Self::apply_workspace_edit);
        registrar.on::<DocumentSymbolsResolved>().call(Self::on_document_symbols_resolved);
        registrar.on::<symbol::WorkspaceSymbolQuery>().call(Self::search_workspace_symbols);

        registrar.on::<DiagnosticsPublished>().call(Self::on_diagnostics_published);
        registrar.on::<DiagnosticsReported>().call(Self::on_diagnostics_reported);
        registrar.on::<DiagnosticsStale>().call(Self::on_diagnostics_stale);
        registrar.on::<EditorIdle>().call(Self::on_idle);

        registrar.register_decoration(DiagnosticDecorationProvider);
        registrar.register_gutter(DiagnosticGutter);

        // The prompt's and the pickers' own keys. They live here rather than in a keymap that
        // binds this plugin's actions, because the modes they are scoped to are this plugin's:
        // nothing else can be in one, and nothing else should have to know it exists.
        let layer = registrar.keymaps_mut().push_layer(LayerId::new("keydo_lsp.defaults"), 0);
        layer.bind::<rename::RenameMode>().action::<rename::CommitRename>().keys("Enter");
        layer.bind::<rename::RenameMode>().action::<rename::CancelRename>().keys("Esc");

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

        // One mode serves both symbol searches: the rows are the same thing, found two ways.
        layer.bind::<symbol::SymbolsMode>().action::<symbol::OpenSymbolSelection>().keys("Enter");
        layer.bind::<symbol::SymbolsMode>().action::<symbol::NextSymbol>().keys("Down");
        layer.bind::<symbol::SymbolsMode>().action::<symbol::PrevSymbol>().keys("Up");
        layer.bind::<symbol::SymbolsMode>().action::<symbol::CancelSymbols>().keys("Esc");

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

    #[test]
    fn a_file_is_closed_once_the_last_buffer_holding_it_goes() {
        let mut plugin = LspPlugin::default();
        let mut received = plugin.servers.connect(key("rust-analyzer"));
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

    #[test]
    fn the_last_document_closing_winds_the_server_down() {
        let mut plugin = LspPlugin::default();
        let mut received = plugin.servers.connect(key("rust-analyzer"));
        plugin.capabilities.insert(key("rust-analyzer"), Capabilities::default());
        plugin.in_flight.insert((key("rust-analyzer"), Feature::Hover), 7);
        track(&mut plugin, 1, "/work/a.rs", vec![key("rust-analyzer")]);
        track(&mut plugin, 2, "/work/b.rs", vec![key("rust-analyzer")]);

        plugin.on_buffer_closed(&1).expect("closes");
        assert!(plugin.servers.is_running(&key("rust-analyzer")), "b.rs is open");
        assert!(plugin.capabilities.contains_key(&key("rust-analyzer")));

        plugin.on_buffer_closed(&2).expect("closes");
        assert!(!plugin.servers.is_running(&key("rust-analyzer")));
        assert!(plugin.capabilities.is_empty(), "a server that is gone offers nothing");
        assert!(plugin.in_flight.is_empty(), "nothing is waiting on a connection that has gone");
        assert!(matches!(sent(&mut received).last(), Some(Outbound::Shutdown)));
    }

    /// A document is its URI to a server, and the buffer would otherwise still write to the
    /// old path — so both ends have to be told.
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
        let mut received = plugin.servers.connect(key("rust-analyzer"));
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
