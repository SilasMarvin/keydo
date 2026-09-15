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
use std::collections::HashSet;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use keydo_core::buffer::BufferId;
use keydo_core::buffer::core::BufferSource;
use keydo_core::buffer::core::FileLoad;
use keydo_core::buffer::events::BufferEdit;
use keydo_core::buffer::events::ClosedBuffer;
use keydo_core::buffer::events::EditedBuffer;
use keydo_core::buffer::events::OpenedBuffer;
use keydo_core::buffer::events::RefreshedBuffer;
use keydo_core::buffer::events::SavedBuffer;
use keydo_core::context::ExecutionContext;
use keydo_core::context::KeydoContext;
use keydo_core::dispatch::DispatchBus;
use keydo_core::idle::EditorIdle;
use keydo_core::indent::IndentStyle;
use keydo_core::notification::Notification;
use keydo_core::notification::UserNotification;
use keydo_core::plugin::Plugin;
use keydo_core::plugin::PluginRegistrar;
use keydo_core::plugin::PluginResult;
use keydo_core::plugin::deps::anyhow;
use keydo_core::tui::widget::editor::Editor;
use keydo_core::window::RenderHandle;
use keydo_core::window::WindowClosed;
use keydo_core::window::WindowId;
use keydo_core::window::WindowOpened;
use keydo_core_actions::FilePosition;
use keydo_core_actions::OpenFile;
use keydo_core_actions::OpenFileArgs;
use keydo_stdx::range::Range;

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
use crate::diagnostic::Diagnostic;
use crate::diagnostic::Diagnostics;
use crate::diagnostic::DiagnosticsPublished;
use crate::diagnostic::DiagnosticsReported;
use crate::diagnostic::DiagnosticsStale;
use crate::diagnostic::Provider;
use crate::diagnostic::PublishedDiagnostics;
use crate::diagnostic::ReportedDiagnostics;
use crate::diagnostic::StaleDiagnostics;
use crate::diagnostic::WireDiagnostic;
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
use crate::references::ReferencesResolved;
use crate::references::ResolvedReferences;
use crate::rename::RenameRequest;
use crate::rename::RenameRequested;
use crate::rename::RenameResolved;
use crate::server::Notice;
use crate::server::RequestFailed;
use crate::server::Servers;
use crate::status::Counts;
use crate::status::ServerStatusChanged;
use crate::symbol::DocumentSymbolsResolved;
use crate::symbol::ResolvedSymbols;

/// A buffer the servers have been told about, so an edit can be forwarded without going back
/// to the config or re-deriving the language.
struct Tracked {
    uri: String,
    /// The same file as `uri`, kept decoded because every publish arrives keyed by path.
    path: PathBuf,
    servers: Vec<Attached>,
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
    attached: Attached,
    /// The buffer they were offered for, and the version it was at when they were asked for.
    origin: Origin,
    offered: Vec<code_action::Offered>,
}

/// One server this buffer was opened against. The root is kept because it is half the key a
/// notice is addressed by, and it is derived from the file rather than the editor's own root.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct Attached {
    name: String,
    root: PathBuf,
}

#[derive(Default)]
pub struct LspPlugin {
    config: Config,
    servers: Servers,
    tracked: HashMap<BufferId, Tracked>,
    /// The last thing each stream said about a file, by path then provider. A server
    /// publishes once per change, not once per reader, so a buffer that opens a file the
    /// server has already diagnosed would otherwise sit undecorated until the next edit.
    ///
    /// Keyed by provider rather than by server name because one server answers on two
    /// channels with different things, and each channel's set is complete only for itself.
    published: HashMap<PathBuf, HashMap<Provider, Vec<WireDiagnostic>>>,
    /// Buffers edited since the last quiet moment, waiting to be asked about. Only servers
    /// that serve `textDocument/diagnostic` use this; the rest push without being asked.
    pulls_due: HashSet<BufferId>,
    /// The last `resultId` each server gave for a file, handed back so it can answer
    /// "unchanged" rather than resending a whole file's diagnostics.
    result_ids: HashMap<(Attached, PathBuf), String>,
    /// The goto request in flight for each server, so a second one supersedes rather than
    /// races the first. Two answers to the same question is two jumps.
    in_flight_definition: HashMap<Attached, i64>,
    /// The same, for hover.
    in_flight_hover: HashMap<Attached, i64>,
    /// The same, for find references. A second question supersedes the first rather than
    /// opening two pickers over each other.
    in_flight_references: HashMap<Attached, i64>,
    /// The same, for code actions.
    in_flight_code_actions: HashMap<Attached, i64>,
    /// The same, for this file's symbols.
    in_flight_document_symbols: HashMap<Attached, i64>,
    /// The same, for a project search — where superseding matters most, because a question
    /// goes out every time the query changes. Keyed by the search as well as the server: two
    /// searches can be open, and neither supersedes the other's questions.
    in_flight_workspace_symbols: HashMap<(u64, Attached), i64>,
    /// Answers waiting for their pickers, by the number the pane showing one was launched
    /// with. Parked here because the window that asked and the window that shows the list are
    /// not the same window, and keyed rather than a single slot because two questions can be
    /// in the air at once — a double-tapped key is two — and a pane that found someone else's
    /// answer would be a pane with nothing in it.
    references: HashMap<u64, ParkedLocations>,
    /// The same, for code actions — but held past the picker opening rather than claimed by
    /// it. A row names the action it would take instead of carrying it, so the offers have to
    /// still be here when one is chosen, along with the server that can fill in its edit.
    code_actions: HashMap<u64, ParkedActions>,
    /// The same, for this file's symbols.
    document_symbols: HashMap<u64, Vec<symbol::Symbol>>,
    /// Where the open project searches are putting their results. Set by a picker each time
    /// its query changes and read by whatever answers, which is how an answer reaches a window
    /// that was not there when the question was framed.
    workspace_symbol_results: symbol::Results,
    next_batch: u64,
    /// Each window's hover panel, so an answer can be put in the one that asked.
    hover_panels: HashMap<WindowId, RenderHandle<HoverPanel>>,
    /// What each running server said it can do, so a feature it never offered is reported as
    /// that rather than sent and failed.
    capabilities: HashMap<Attached, Capabilities>,
    /// Every open window, so a workspace edit can be offered to all of them: a plugin handler
    /// has no window of its own, and the buffer for a renamed file may be in any of them.
    windows: HashSet<WindowId>,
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
            started.push(Attached { name, root });
        }
        if started.is_empty() {
            return Ok(());
        }

        // A file the servers already diagnosed — the picker previewed it, or this is a second
        // view of something already open — gets what they last said right now. Nothing else
        // would prompt a publish: the servers hold this document already and see no change.
        for (provider, diagnostics) in self.published.get(&path).into_iter().flatten() {
            apply_diagnostics(&mut buffer_arc.write(), provider, diagnostics);
        }

        self.tracked.insert(*buffer_id, Tracked { uri, path, servers: started });
        // A server that answers diagnostics on request says nothing until asked, so a file
        // just opened would sit undiagnosed until its first keystroke.
        self.pulls_due.insert(*buffer_id);
        Ok(())
    }

    /// Tells the servers a file is gone once the last buffer holding it closes. A file open in
    /// two places is still open after one of them goes, so the notice waits for the last: a
    /// server that is told a document closed drops its diagnostics for it.
    fn on_buffer_closed(
        &mut self,
        buffer_id: &BufferId,
        _ctx: &mut dyn KeydoContext,
    ) -> PluginResult {
        let Some(closed) = self.tracked.remove(buffer_id) else {
            return Ok(());
        };
        if !self.buffers_for_path(&closed.path).is_empty() {
            return Ok(());
        }

        self.published.remove(&closed.path);
        for attached in &closed.servers {
            self.servers.notify(
                &attached.name,
                &attached.root,
                Notice::DidClose { uri: closed.uri.clone() },
            );
            // A language server with nothing open is a long-running process holding a whole
            // project's analysis for nobody. Starting one again is slow, but paying that when
            // a file is reopened beats paying for it the whole time it is not.
            // What a result id described belongs to the server that minted it; handing one to
            // a process that has since restarted asks it to compare against nothing it has.
            self.result_ids.remove(&(attached.clone(), closed.path.clone()));
            if !self.tracked.values().any(|tracked| tracked.servers.contains(attached)) {
                tracing::info!(server = %attached.name, "last document closed; winding down");
                self.servers.shutdown(&attached.name, &attached.root);
                self.capabilities.remove(attached);
                self.result_ids.retain(|(server, _), _| server != attached);
                self.in_flight_definition.remove(attached);
                self.in_flight_hover.remove(attached);
            }
        }
        Ok(())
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
        self.pulls_due.insert(edit.buffer_id);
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
        let (version, text) = {
            let buffer = buffer_arc.read();
            (buffer.history.mutation_epoch() as i64, buffer.rope.to_string())
        };
        let notice = Notice::DidChange { uri: tracked.uri.clone(), version, text };
        for attached in tracked.servers.clone() {
            self.servers.notify(&attached.name, &attached.root, notice.clone());
        }
        self.pulls_due.insert(*buffer_id);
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

    /// Replace this server's diagnostics for the named file, in every buffer holding it.
    /// Positions resolve against each rope as it is *now*: a buffer may have moved on since
    /// the server diagnosed it, and marks take it from there.
    fn on_diagnostics_published(
        &mut self,
        published: &PublishedDiagnostics,
        ctx: &mut dyn KeydoContext,
    ) -> PluginResult {
        let buffer_ids = self.buffers_for_path(&published.path);
        if buffer_ids.is_empty() {
            // Diagnostics for a file no buffer holds — a dependency, or a closed tab.
            tracing::debug!(
                server = %published.server,
                "diagnostics for an untracked file: {}",
                published.path.display()
            );
            return Ok(());
        }

        // Kept so a buffer opened on this file later starts out decorated. Held only for paths
        // something is tracking, which is what `forget_closed_buffers` bounds.
        let provider = Provider::pushed_by(&published.server);
        self.published
            .entry(published.path.clone())
            .or_default()
            .insert(provider.clone(), published.diagnostics.clone());

        for buffer_id in buffer_ids {
            let Some(buffer_arc) = ctx.buffers().get(buffer_id) else {
                continue;
            };
            if is_stale(&buffer_arc.read(), published.version) {
                // Computed against text the buffer has moved on from. Resolving it now would
                // put the squiggles at coordinates that mean something else; the server has
                // our newer version already and will say so again.
                tracing::debug!(
                    server = %published.server,
                    "dropping diagnostics for version {:?}; the buffer has moved on",
                    published.version
                );
                continue;
            }
            let resolved =
                apply_diagnostics(&mut buffer_arc.write(), &provider, &published.diagnostics);
            tracing::debug!(
                server = %published.server,
                "{} of {} diagnostics resolved into marks",
                resolved,
                published.diagnostics.len()
            );
        }
        Ok(())
    }

    fn on_server_capabilities(
        &mut self,
        learned: &LearnedCapabilities,
        _ctx: &mut dyn KeydoContext,
    ) -> PluginResult {
        let attached = Attached { name: learned.server.clone(), root: learned.root.clone() };
        self.capabilities.insert(attached, learned.capabilities.clone());
        Ok(())
    }

    /// Asks every attached server that offers it where the symbol under the cursor is defined.
    ///
    /// The window is captured here, while we are in it, and travels with the request: the
    /// answer arrives on the server's task, which has no window of its own to jump in.
    pub fn goto_definition(
        &mut self,
        _payload: &(),
        ctx: &mut dyn ExecutionContext,
    ) -> keydo_core::action::PluginActionResult {
        let window_id = ctx.window_dispatch().window_id();
        let Some(buffer_id) = ctx.window().active_buffer_id() else {
            return Ok(keydo_core::action::PluginActionOutcome::Done);
        };
        let Some(cursor) = self.cursor_position(buffer_id, ctx) else {
            return Ok(keydo_core::action::PluginActionOutcome::Done);
        };
        let Some(tracked) = self.tracked.get(&buffer_id) else {
            return Ok(keydo_core::action::PluginActionOutcome::Done);
        };

        let uri = tracked.uri.clone();
        let servers: Vec<Attached> = tracked.servers.clone();
        let dispatch = ctx.dispatch().clone();
        let mut asked = false;
        for attached in servers {
            if !self.offers(&attached, Feature::Definition) {
                continue;
            }
            if let Some(previous) = self.in_flight_definition.remove(&attached) {
                self.servers.cancel(&attached.name, &attached.root, previous);
            }
            let dispatch = dispatch.clone();
            let server_name = attached.name.clone();
            let params = serde_json::json!({
                "textDocument": { "uri": uri },
                "position": { "line": cursor.line, "character": cursor.character },
            });
            let id = self.servers.request(
                &attached.name,
                &attached.root,
                "textDocument/definition",
                params,
                Box::new(move |answer| match answer {
                    Ok(result) => {
                        let mut targets = goto::all_targets(&result);
                        match targets.len() {
                            // The same shape of failure as a server that does not offer goto
                            // at all, which is already reported as an error.
                            0 => dispatch.dispatch_event::<UserNotification>(Notification::error(
                                "No definition found",
                            )),
                            // One answer is not a list. Opening a picker to press Enter on its
                            // only row would be asking for a second key press to do what the
                            // first one already said.
                            1 => {
                                dispatch.dispatch_event::<DefinitionResolved>(ResolvedDefinition {
                                    window_id,
                                    target: targets.remove(0),
                                });
                            }
                            // A trait method, a macro, an item behind two cfgs: more than one
                            // place is a real answer, and taking the first of them silently
                            // picks for the user.
                            _ => {
                                dispatch.dispatch_event::<ReferencesResolved>(ResolvedReferences {
                                    window_id,
                                    title: "Definitions".into(),
                                    targets,
                                });
                            }
                        }
                    }
                    // A superseded question is not a failure: the user asked again, which is
                    // the answer they wanted.
                    Err(RequestFailed::Cancelled) => {}
                    Err(failure) => Self::report_failure(&dispatch, &server_name, &failure),
                }),
            );
            // `None` means the connection was gone, so nothing was asked and nothing will
            // answer. Counting it would leave the user with neither a jump nor an error.
            let Some(id) = id else { continue };
            self.in_flight_definition.insert(attached, id);
            asked = true;
        }
        if !asked {
            return Err(anyhow::anyhow!(
                "No language server here offers {}",
                Feature::Definition.label()
            ));
        }
        Ok(keydo_core::action::PluginActionOutcome::Done)
    }

    /// Asks the server to reformat this document.
    pub fn format(
        &mut self,
        _payload: &(),
        ctx: &mut dyn ExecutionContext,
    ) -> keydo_core::action::PluginActionResult {
        let window_id = ctx.window_dispatch().window_id();
        let Some(buffer_id) = ctx.window().active_buffer_id() else {
            return Ok(keydo_core::action::PluginActionOutcome::Done);
        };
        let Some(buffer_arc) = ctx.buffers().get(buffer_id) else {
            return Ok(keydo_core::action::PluginActionOutcome::Done);
        };
        let editor_config = &ctx.config().editor;
        let indent_width = editor_config.indent_width as u64;
        let insert_spaces = !matches!(editor_config.indent_style, IndentStyle::Tabs);
        let origin = Origin { buffer_id, epoch: buffer_arc.read().history.mutation_epoch() };
        let Some(tracked) = self.tracked.get(&buffer_id) else {
            return Ok(keydo_core::action::PluginActionOutcome::Done);
        };

        let uri = tracked.uri.clone();
        let servers: Vec<Attached> = tracked.servers.clone();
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
        Ok(keydo_core::action::PluginActionOutcome::Done)
    }

    /// Hands formatting edits to the window that asked for them.
    fn on_formatting_resolved(
        &mut self,
        resolved: &ResolvedFormatting,
        ctx: &mut dyn KeydoContext,
    ) -> PluginResult {
        let request =
            keydo_core::action::ActionRequest::typed_widget::<ApplyEdits, _>(ApplyEditsArgs {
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
    pub fn hover(
        &mut self,
        _payload: &(),
        ctx: &mut dyn ExecutionContext,
    ) -> keydo_core::action::PluginActionResult {
        let window_id = ctx.window_dispatch().window_id();
        let Some(buffer_id) = ctx.window().active_buffer_id() else {
            return Ok(keydo_core::action::PluginActionOutcome::Done);
        };
        let Some(cursor) = self.cursor_char(buffer_id, ctx) else {
            return Ok(keydo_core::action::PluginActionOutcome::Done);
        };
        let Some(position) = self.cursor_position(buffer_id, ctx) else {
            return Ok(keydo_core::action::PluginActionOutcome::Done);
        };
        let Some(tracked) = self.tracked.get(&buffer_id) else {
            return Ok(keydo_core::action::PluginActionOutcome::Done);
        };

        let uri = tracked.uri.clone();
        let servers: Vec<Attached> = tracked.servers.clone();
        let dispatch = ctx.dispatch().clone();
        let mut asked = false;
        for attached in servers {
            if !self.offers(&attached, Feature::Hover) {
                continue;
            }
            if let Some(previous) = self.in_flight_hover.remove(&attached) {
                self.servers.cancel(&attached.name, &attached.root, previous);
            }
            let dispatch = dispatch.clone();
            let params = serde_json::json!({
                "textDocument": { "uri": uri },
                "position": { "line": position.line, "character": position.character },
            });
            let id = self.servers.request(
                &attached.name,
                &attached.root,
                "textDocument/hover",
                params,
                Box::new(move |answer| match answer {
                    Ok(result) => {
                        if let Some(contents) = hover::contents_of(&result) {
                            dispatch.dispatch_event::<HoverResolved>(ResolvedHover {
                                window_id,
                                asked_at: cursor,
                                contents,
                            });
                        }
                    }
                    Err(err) => tracing::debug!("hover failed: {err}"),
                }),
            );
            let Some(id) = id else { continue };
            self.in_flight_hover.insert(attached, id);
            asked = true;
        }
        if !asked {
            return Err(anyhow::anyhow!(
                "No language server here offers {}",
                Feature::Hover.label()
            ));
        }
        Ok(keydo_core::action::PluginActionOutcome::Done)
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
        self.in_flight_hover.clear();
        let request =
            keydo_core::action::ActionRequest::typed_plugin::<ShowHover, _>(ShowHoverArgs {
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
        payload: &keydo_core::action::ParsedActionParams<ShowHoverArgs>,
        ctx: &mut dyn ExecutionContext,
    ) -> keydo_core::action::PluginActionResult {
        let still_there = ctx
            .window()
            .active_buffer_id()
            .and_then(|buffer_id| self.cursor_char(buffer_id, ctx))
            .is_some_and(|cursor| cursor == payload.params.asked_at);
        if !still_there {
            return Ok(keydo_core::action::PluginActionOutcome::Done);
        }
        let contents = payload.params.contents.clone();
        let asked_at = payload.params.asked_at;
        if let Some(handle) = self.hover_panels.get(&ctx.window_dispatch().window_id()).copied() {
            ctx.window().with_render(handle, move |panel| panel.show(contents, asked_at));
        }
        Ok(keydo_core::action::PluginActionOutcome::Done)
    }

    /// Where the cursor is, as a char offset.
    fn cursor_char(&self, buffer_id: BufferId, ctx: &mut dyn ExecutionContext) -> Option<usize> {
        let buffer_arc = ctx.buffers().get(buffer_id)?;
        let window = ctx.window();
        let editor = window.main_ref::<Editor>()?;
        let selection = editor.document.selection().clone();
        let buffer = buffer_arc.read();
        Some(selection.primary().cursor(buffer.rope.slice(..)))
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
        self.in_flight_definition.clear();
        let request =
            keydo_core::action::ActionRequest::typed_plugin::<OpenFile, _>(OpenFileArgs {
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
    pub fn find_references(
        &mut self,
        _payload: &(),
        ctx: &mut dyn ExecutionContext,
    ) -> keydo_core::action::PluginActionResult {
        let window_id = ctx.window_dispatch().window_id();
        let Some(buffer_id) = ctx.window().active_buffer_id() else {
            return Ok(keydo_core::action::PluginActionOutcome::Done);
        };
        let Some(cursor) = self.cursor_position(buffer_id, ctx) else {
            return Ok(keydo_core::action::PluginActionOutcome::Done);
        };
        let Some(tracked) = self.tracked.get(&buffer_id) else {
            return Ok(keydo_core::action::PluginActionOutcome::Done);
        };

        let uri = tracked.uri.clone();
        let servers: Vec<Attached> = tracked.servers.clone();
        let dispatch = ctx.dispatch().clone();
        let mut asked = false;
        for attached in servers {
            if !self.offers(&attached, Feature::References) {
                continue;
            }
            if let Some(previous) = self.in_flight_references.remove(&attached) {
                self.servers.cancel(&attached.name, &attached.root, previous);
            }
            let dispatch = dispatch.clone();
            let params = serde_json::json!({
                "textDocument": { "uri": uri },
                "position": { "line": cursor.line, "character": cursor.character },
                // The declaration is one of the places the symbol is, and a list that cannot
                // take you back to it is a worse list.
                "context": { "includeDeclaration": true },
            });
            let server_name = attached.name.clone();
            let id = self.servers.request(
                &attached.name,
                &attached.root,
                "textDocument/references",
                params,
                Box::new(move |answer| match answer {
                    Ok(result) => {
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
                    }
                    Err(RequestFailed::Cancelled) => {}
                    Err(failure) => Self::report_failure(&dispatch, &server_name, &failure),
                }),
            );
            let Some(id) = id else { continue };
            self.in_flight_references.insert(attached, id);
            asked = true;
        }
        if !asked {
            return Err(anyhow::anyhow!(
                "No language server here offers {}",
                Feature::References.label()
            ));
        }
        Ok(keydo_core::action::PluginActionOutcome::Done)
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
        self.in_flight_references.clear();
        self.next_batch += 1;
        let batch = self.next_batch;
        self.references.insert(
            batch,
            ParkedLocations { title: resolved.title.clone(), targets: resolved.targets.clone() },
        );
        while self.references.len() > picker::UNCLAIMED_LIMIT {
            let Some(oldest) = self.references.keys().min().copied() else { break };
            self.references.remove(&oldest);
        }
        let request = keydo_core::action::ActionRequest::typed_plugin::<
            references::OpenReferences,
            _,
        >(picker::BatchArgs { batch })?;
        if let Some(invocation) = request.resolve(ctx.action_registry())? {
            ctx.dispatch().dispatch_action_to(resolved.window_id, invocation);
        }
        Ok(())
    }

    /// Launches the floating client that will hold the picker.
    pub(crate) fn open_references(
        &mut self,
        payload: &keydo_core::action::ParsedActionParams<picker::BatchArgs>,
        ctx: &mut dyn ExecutionContext,
    ) -> keydo_core::action::PluginActionResult {
        references::spawn_float(ctx, payload.params.batch)
    }

    /// Mounts the picker, in the floating client.
    pub(crate) fn show_references(
        &mut self,
        payload: &keydo_core::action::ParsedActionParams<picker::BatchArgs>,
        ctx: &mut dyn ExecutionContext,
    ) -> keydo_core::action::PluginActionResult {
        // A pane shows the answer it was launched for, and claims it: nothing else will.
        let Some(parked) = self.references.remove(&payload.params.batch) else {
            return Ok(keydo_core::action::PluginActionOutcome::Done);
        };
        references::mount(ctx, &parked.title, parked.targets);
        Ok(keydo_core::action::PluginActionOutcome::Done)
    }

    /// Asks every attached server what it can do to the code the selection covers.
    pub fn code_actions(
        &mut self,
        _payload: &(),
        ctx: &mut dyn ExecutionContext,
    ) -> keydo_core::action::PluginActionResult {
        let window_id = ctx.window_dispatch().window_id();
        let Some(buffer_id) = ctx.window().active_buffer_id() else {
            return Ok(keydo_core::action::PluginActionOutcome::Done);
        };
        let Some(range) = self.selection_range(buffer_id, ctx) else {
            return Ok(keydo_core::action::PluginActionOutcome::Done);
        };
        let Some(buffer_arc) = ctx.buffers().get(buffer_id) else {
            return Ok(keydo_core::action::PluginActionOutcome::Done);
        };
        let origin = Origin { buffer_id, epoch: buffer_arc.read().history.mutation_epoch() };
        let Some(tracked) = self.tracked.get(&buffer_id) else {
            return Ok(keydo_core::action::PluginActionOutcome::Done);
        };

        let uri = tracked.uri.clone();
        let path = tracked.path.clone();
        let servers: Vec<Attached> = tracked.servers.clone();
        // The diagnostics the client already holds over that range. A quickfix is a fix *for*
        // one, and the protocol has no other way for the server to know which it should be
        // fixing — so a request sent without them gets the refactors and none of the fixes.
        let context = self.diagnostics_over(&path, range);
        let dispatch = ctx.dispatch().clone();
        let mut asked = false;
        for attached in servers {
            if !self.offers(&attached, Feature::CodeAction) {
                continue;
            }
            if let Some(previous) = self.in_flight_code_actions.remove(&attached) {
                self.servers.cancel(&attached.name, &attached.root, previous);
            }
            let dispatch = dispatch.clone();
            let offered_by = attached.clone();
            let params = serde_json::json!({
                "textDocument": { "uri": uri },
                "range": range,
                "context": { "diagnostics": context },
            });
            let id = self.servers.request(
                &attached.name,
                &attached.root,
                "textDocument/codeAction",
                params,
                Box::new(move |answer| match answer {
                    Ok(result) => {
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
                    }
                    Err(RequestFailed::Cancelled) => {}
                    Err(err) => {
                        dispatch.dispatch_event::<UserNotification>(Notification::error(
                            err.to_string(),
                        ));
                    }
                }),
            );
            let Some(id) = id else { continue };
            self.in_flight_code_actions.insert(attached, id);
            asked = true;
        }
        if !asked {
            return Err(anyhow::anyhow!(
                "No language server here offers {}",
                Feature::CodeAction.label()
            ));
        }
        Ok(keydo_core::action::PluginActionOutcome::Done)
    }

    /// Parks the offers and asks the window that wanted them to open the picker.
    fn on_code_actions_resolved(
        &mut self,
        resolved: &ResolvedCodeActions,
        ctx: &mut dyn KeydoContext,
    ) -> PluginResult {
        self.in_flight_code_actions.clear();
        self.next_batch += 1;
        let batch = self.next_batch;
        self.code_actions.insert(
            batch,
            ParkedActions {
                attached: resolved.attached.clone(),
                origin: resolved.origin,
                offered: resolved.offered.clone(),
            },
        );
        while self.code_actions.len() > picker::UNCLAIMED_LIMIT {
            let Some(oldest) = self.code_actions.keys().min().copied() else { break };
            self.code_actions.remove(&oldest);
        }
        let request = keydo_core::action::ActionRequest::typed_plugin::<
            code_action::OpenCodeActions,
            _,
        >(code_action::BatchArgs { batch })?;
        if let Some(invocation) = request.resolve(ctx.action_registry())? {
            ctx.dispatch().dispatch_action_to(resolved.window_id, invocation);
        }
        Ok(())
    }

    /// Launches the floating client that will hold the picker.
    pub fn open_code_actions(
        &mut self,
        payload: &keydo_core::action::ParsedActionParams<code_action::BatchArgs>,
        ctx: &mut dyn ExecutionContext,
    ) -> keydo_core::action::PluginActionResult {
        code_action::spawn_float(ctx, payload.params.batch)
    }

    /// Mounts the picker, in the floating client.
    ///
    /// The titles cross and the edits stay: a row names what it would do, and the doing
    /// happens back here where the answer already is.
    pub fn show_code_actions(
        &mut self,
        payload: &keydo_core::action::ParsedActionParams<code_action::BatchArgs>,
        ctx: &mut dyn ExecutionContext,
    ) -> keydo_core::action::PluginActionResult {
        let Some(parked) = self.code_actions.get(&payload.params.batch) else {
            return Ok(keydo_core::action::PluginActionOutcome::Done);
        };
        let titles = parked.offered.iter().map(|offered| offered.title.clone()).collect();
        code_action::mount(ctx, payload.params.batch, titles);
        Ok(keydo_core::action::PluginActionOutcome::Done)
    }

    /// Performs the action the picker settled on.
    pub fn apply_code_action(
        &mut self,
        payload: &keydo_core::action::ParsedActionParams<code_action::ChoiceArgs>,
        ctx: &mut dyn ExecutionContext,
    ) -> keydo_core::action::PluginActionResult {
        // Taken, not read: the question has been answered, and the other offers were answers
        // to the same one.
        let Some(mut parked) = self.code_actions.remove(&payload.params.batch) else {
            return Ok(keydo_core::action::PluginActionOutcome::Done);
        };
        if payload.params.index >= parked.offered.len() {
            return Ok(keydo_core::action::PluginActionOutcome::Done);
        }
        let chosen = parked.offered.swap_remove(payload.params.index);
        tracing::info!("applying code action: {}", chosen.title);
        // The list was asked for without its edits, so most arrive here with nothing to apply
        // and the server is asked for this one — and only this one.
        let Some(edit) = chosen.edit else {
            return self.resolve_code_action(&parked.attached, parked.origin, chosen, ctx);
        };
        self.apply_workspace_edit(&ResolvedEdit { edit, origin: parked.origin }, ctx)?;
        Ok(keydo_core::action::PluginActionOutcome::Done)
    }

    /// Asks the server to fill in the edit for the action that was chosen, and applies it when
    /// it comes back.
    fn resolve_code_action(
        &mut self,
        attached: &Attached,
        origin: Origin,
        chosen: code_action::Offered,
        ctx: &mut dyn ExecutionContext,
    ) -> keydo_core::action::PluginActionResult {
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
        Ok(keydo_core::action::PluginActionOutcome::Done)
    }

    /// The diagnostics this client holds for `path` that touch `range`.
    ///
    /// Read from the last publish rather than from the buffer's marks: what the server wants
    /// back is what it sent, and the marks have been through `Diagnostic::from_wire`. A buffer
    /// edited since then has moved the text under these ranges, which is the same staleness
    /// every client has here.
    fn diagnostics_over(&self, path: &Path, range: position::Range) -> Vec<WireDiagnostic> {
        let Some(streams) = self.published.get(path) else {
            return Vec::new();
        };
        let at = |position: position::Position| (position.line, position.character);
        streams
            .values()
            .flatten()
            .filter(|diagnostic| {
                at(diagnostic.range.start) <= at(range.end)
                    && at(range.start) <= at(diagnostic.range.end)
            })
            .cloned()
            .collect()
    }

    /// What the selection covers in `buffer_id`, in the coordinates a server speaks.
    ///
    /// The whole selection rather than the cursor, because that is the difference between
    /// being offered "extract into function" and not.
    fn selection_range(
        &self,
        buffer_id: BufferId,
        ctx: &mut dyn ExecutionContext,
    ) -> Option<position::Range> {
        let buffer_arc = ctx.buffers().get(buffer_id)?;
        let window = ctx.window();
        let editor = window.main_ref::<Editor>()?;
        let selection = editor.document.selection().clone();
        let buffer = buffer_arc.read();
        let text = buffer.rope.slice(..);
        let primary = selection.primary();
        Some(position::Range {
            start: position::char_to_position(text, primary.from()),
            end: position::char_to_position(text, primary.to()),
        })
    }

    /// Asks the server what is in this file.
    pub fn document_symbols(
        &mut self,
        _payload: &(),
        ctx: &mut dyn ExecutionContext,
    ) -> keydo_core::action::PluginActionResult {
        let window_id = ctx.window_dispatch().window_id();
        let Some(buffer_id) = ctx.window().active_buffer_id() else {
            return Ok(keydo_core::action::PluginActionOutcome::Done);
        };
        let Some(tracked) = self.tracked.get(&buffer_id) else {
            return Ok(keydo_core::action::PluginActionOutcome::Done);
        };

        let uri = tracked.uri.clone();
        let path = tracked.path.clone();
        let servers: Vec<Attached> = tracked.servers.clone();
        let dispatch = ctx.dispatch().clone();
        // The file the answer will be about, so its columns can be converted out of the
        // UTF-16 units a server counts in rather than guessed at.
        let buffers = Arc::clone(ctx.buffers());
        let mut asked = false;
        for attached in servers {
            if !self.offers(&attached, Feature::DocumentSymbol) {
                continue;
            }
            if let Some(previous) = self.in_flight_document_symbols.remove(&attached) {
                self.servers.cancel(&attached.name, &attached.root, previous);
            }
            let dispatch = dispatch.clone();
            let path = path.clone();
            let buffers = Arc::clone(&buffers);
            let params = serde_json::json!({ "textDocument": { "uri": uri } });
            let server_name = attached.name.clone();
            let id = self.servers.request(
                &attached.name,
                &attached.root,
                "textDocument/documentSymbol",
                params,
                Box::new(move |answer| match answer {
                    Ok(result) => {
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
                    }
                    Err(RequestFailed::Cancelled) => {}
                    Err(failure) => Self::report_failure(&dispatch, &server_name, &failure),
                }),
            );
            let Some(id) = id else { continue };
            self.in_flight_document_symbols.insert(attached, id);
            asked = true;
        }
        if !asked {
            return Err(anyhow::anyhow!(
                "No language server here offers {}",
                Feature::DocumentSymbol.label()
            ));
        }
        Ok(keydo_core::action::PluginActionOutcome::Done)
    }

    /// Parks an answer and asks the window that wanted it to open the picker.
    fn on_document_symbols_resolved(
        &mut self,
        resolved: &ResolvedSymbols,
        ctx: &mut dyn KeydoContext,
    ) -> PluginResult {
        self.in_flight_document_symbols.clear();
        self.next_batch += 1;
        let batch = self.next_batch;
        self.document_symbols.insert(batch, resolved.symbols.clone());
        while self.document_symbols.len() > picker::UNCLAIMED_LIMIT {
            let Some(oldest) = self.document_symbols.keys().min().copied() else { break };
            self.document_symbols.remove(&oldest);
        }
        let request = keydo_core::action::ActionRequest::typed_plugin::<
            symbol::OpenDocumentSymbols,
            _,
        >(picker::BatchArgs { batch })?;
        if let Some(invocation) = request.resolve(ctx.action_registry())? {
            ctx.dispatch().dispatch_action_to(resolved.window_id, invocation);
        }
        Ok(())
    }

    /// Launches the floating client that will hold the picker.
    pub(crate) fn open_document_symbols(
        &mut self,
        payload: &keydo_core::action::ParsedActionParams<picker::BatchArgs>,
        ctx: &mut dyn ExecutionContext,
    ) -> keydo_core::action::PluginActionResult {
        symbol::spawn_document_float(ctx, payload.params.batch)
    }

    /// Mounts the picker, in the floating client.
    pub(crate) fn show_document_symbols(
        &mut self,
        payload: &keydo_core::action::ParsedActionParams<picker::BatchArgs>,
        ctx: &mut dyn ExecutionContext,
    ) -> keydo_core::action::PluginActionResult {
        // A pane shows the answer it was launched for, and claims it: nothing else will.
        let Some(symbols) = self.document_symbols.remove(&payload.params.batch) else {
            return Ok(keydo_core::action::PluginActionOutcome::Done);
        };
        symbol::mount_document(ctx, symbols);
        Ok(keydo_core::action::PluginActionOutcome::Done)
    }

    /// Opens the project search.
    ///
    /// Nothing is asked here and there is no batch to park: a project search has no answer
    /// until there is a query, and the query is typed into a window that does not exist yet.
    pub fn workspace_symbols(
        &mut self,
        _payload: &(),
        ctx: &mut dyn ExecutionContext,
    ) -> keydo_core::action::PluginActionResult {
        if !self.any_server_offers(Feature::WorkspaceSymbol) {
            return Err(anyhow::anyhow!(
                "No language server here offers {}",
                Feature::WorkspaceSymbol.label()
            ));
        }
        // No answer to park, but still a number: it is what tells two open searches apart, so
        // that one's answers are never pushed into the other's list.
        self.next_batch += 1;
        symbol::spawn_workspace_float(ctx, self.next_batch)
    }

    /// Mounts the empty project search, in the floating client.
    pub(crate) fn show_workspace_symbols(
        &mut self,
        payload: &keydo_core::action::ParsedActionParams<picker::BatchArgs>,
        ctx: &mut dyn ExecutionContext,
    ) -> keydo_core::action::PluginActionResult {
        symbol::mount_workspace(
            ctx,
            payload.params.batch,
            Arc::clone(&self.workspace_symbol_results),
        );
        Ok(keydo_core::action::PluginActionOutcome::Done)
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
        let servers: Vec<Attached> = self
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
            let root = root.clone();
            let (batch, generation) = (query.batch, query.generation);
            let params = serde_json::json!({ "query": query.text });
            let id = self.servers.request(
                &attached.name,
                &attached.root,
                "workspace/symbol",
                params,
                Box::new(move |answer| {
                    let Ok(result) = answer else { return };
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
    fn offers(&self, attached: &Attached, feature: Feature) -> bool {
        self.capabilities.get(attached).is_some_and(|caps| feature.offered_by(caps))
    }

    /// Where the cursor is in `buffer_id`, in the coordinates a server speaks.
    /// Opens the rename prompt over the symbol under the cursor.
    ///
    /// Nothing is sent yet: there is no question until a name is typed. The prompt starts
    /// holding the name the symbol has now, read from the buffer rather than asked of the
    /// server, so it appears in the same frame as the keypress.
    pub fn rename(
        &mut self,
        _payload: &(),
        ctx: &mut dyn ExecutionContext,
    ) -> keydo_core::action::PluginActionResult {
        let Some(buffer_id) = ctx.window().active_buffer_id() else {
            return Ok(keydo_core::action::PluginActionOutcome::Done);
        };
        let Some(cursor) = self.cursor_position(buffer_id, ctx) else {
            return Ok(keydo_core::action::PluginActionOutcome::Done);
        };
        let Some(tracked) = self.tracked.get(&buffer_id) else {
            return Err(anyhow::anyhow!(
                "No language server here offers {}",
                Feature::Rename.label()
            ));
        };
        let uri = tracked.uri.clone();
        let servers: Vec<Attached> = tracked.servers.clone();
        if !servers.iter().any(|attached| self.offers(attached, Feature::Rename)) {
            return Err(anyhow::anyhow!(
                "No language server here offers {}",
                Feature::Rename.label()
            ));
        }

        let current = match ctx.buffers().get(buffer_id) {
            Some(buffer_arc) => {
                let buffer = buffer_arc.read();
                let text = buffer.rope.slice(..);
                match position::position_to_char(text, cursor) {
                    Some(at) => rename::word_at(text, at),
                    None => String::new(),
                }
            }
            None => String::new(),
        };

        rename::open(ctx, buffer_id, uri, cursor, current)?;
        Ok(keydo_core::action::PluginActionOutcome::Done)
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
        let servers: Vec<Attached> = tracked.servers.clone();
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

    /// Puts a `WorkspaceEdit` into every file it names. Shared by rename and code actions,
    /// which differ only in how the edit was arrived at.
    ///
    /// A file some buffer holds is edited through the editor showing it, so the change is
    /// undoable and the cursor moves with the text. A file nothing holds is rewritten on disk:
    /// there is no buffer list in keydo, so a modified buffer the user never opened would be a
    /// change they cannot see, review or save.
    fn apply_workspace_edit(
        &mut self,
        resolved: &ResolvedEdit,
        ctx: &mut dyn KeydoContext,
    ) -> PluginResult {
        let dispatch = ctx.dispatch().clone();
        let mut failed = Vec::new();
        // In the order the server asked for: a file rename followed by edits means those
        // edits belong to the file under its new name.
        let changes = apply::merged(&resolved.edit.changes);
        for change in &changes {
            match change {
                workspace::Change::Edits { path, version, edits } => {
                    let open = apply::open_buffers(ctx.buffers(), path);
                    if open.is_empty() {
                        if let Err(err) = apply::apply_to_file(path, edits) {
                            failed.push(err.to_string());
                        }
                        continue;
                    }
                    let edits = serde_json::to_string(edits)?;
                    for buffer in open {
                        // A server that named a version was answering about that document, so
                        // that is what its edits are measured against. Without one, the buffer
                        // the question was asked from is measured as it was when we asked, and
                        // every other as it stands.
                        let base_epoch = match version.and_then(|v| u64::try_from(v).ok()) {
                            Some(version) => version,
                            None if buffer.id == resolved.origin.buffer_id => resolved.origin.epoch,
                            None => buffer.epoch,
                        };
                        // Said here rather than where the edits are dropped: the action goes
                        // to every window, and a buffer open in two of them would say it
                        // twice.
                        if buffer.epoch != base_epoch {
                            failed.push(format!(
                                "{} changed while the server worked, so its edits were dropped",
                                path.display()
                            ));
                            continue;
                        }
                        let request = keydo_core::action::ActionRequest::typed_widget::<
                            ApplyEdits,
                            _,
                        >(ApplyEditsArgs {
                            buffer_id: buffer.id,
                            base_epoch,
                            edits: edits.clone(),
                        })?;
                        // Offered to every window; editors showing anything else ignore it.
                        if let Some(invocation) = request.resolve(ctx.action_registry())? {
                            for window_id in &self.windows {
                                dispatch.dispatch_action_to(*window_id, invocation.clone());
                            }
                        }
                    }
                }
                workspace::Change::Create { path, overwrite, ignore_if_exists } => {
                    if let Err(err) = apply::create(path, *overwrite, *ignore_if_exists) {
                        failed.push(err.to_string());
                    }
                }
                workspace::Change::Rename { from, to, overwrite, ignore_if_exists } => {
                    match apply::rename(from, to, *overwrite, *ignore_if_exists) {
                        Ok(()) => self.retarget_buffers(from, to, ctx),
                        Err(err) => failed.push(err.to_string()),
                    }
                }
                workspace::Change::Delete { path, recursive, ignore_if_not_exists } => {
                    if let Err(err) = apply::delete(path, *recursive, *ignore_if_not_exists) {
                        failed.push(err.to_string());
                    }
                }
            }
        }
        for failure in &failed {
            tracing::error!("workspace edit: {failure}");
        }
        if let Some(first) = failed.first() {
            dispatch.dispatch_event::<UserNotification>(Notification::error(first.clone()));
        }
        Ok(())
    }

    /// Points any buffer holding `from` at `to`, and tells the servers.
    ///
    /// A buffer whose file moved out from under it still writes to the old path on the next
    /// save, which would put the file back and leave two copies. The servers are told the old
    /// document closed and the new one opened, because to them a document is its URI.
    fn retarget_buffers(&mut self, from: &Path, to: &Path, ctx: &mut dyn KeydoContext) {
        for buffer_id in self.buffers_for_path(from) {
            let Some(buffer) = ctx.buffers().get(buffer_id) else { continue };
            {
                let mut guard = buffer.write();
                let BufferSource::File { load, .. } = &guard.source else { continue };
                guard.source = BufferSource::File { path: to.to_path_buf(), load: load.clone() };
            }
            let Some(tracked) = self.tracked.get_mut(&buffer_id) else { continue };
            let old_uri = std::mem::replace(&mut tracked.uri, uri::from_path(to));
            tracked.path = to.to_path_buf();
            for attached in tracked.servers.clone() {
                self.servers.notify(
                    &attached.name,
                    &attached.root,
                    Notice::DidClose { uri: old_uri.clone() },
                );
            }
            self.pulls_due.insert(buffer_id);
        }
    }

    fn cursor_position(
        &self,
        buffer_id: BufferId,
        ctx: &mut dyn ExecutionContext,
    ) -> Option<position::Position> {
        let buffer_arc = ctx.buffers().get(buffer_id)?;
        let window = ctx.window();
        let editor = window.main_ref::<Editor>()?;
        let selection = editor.document.selection().clone();
        let buffer = buffer_arc.read();
        let text = buffer.rope.slice(..);
        Some(position::char_to_position(text, selection.primary().cursor(text)))
    }

    /// Asks for diagnostics once the editing stops.
    ///
    /// A server that serves them on request is not told to work on every keystroke: it is
    /// asked once the user pauses, which is the difference between a responsive editor and one
    /// that recomputes a file's analysis per character.
    fn on_idle(&mut self, _payload: &(), ctx: &mut dyn KeydoContext) -> PluginResult {
        for buffer_id in std::mem::take(&mut self.pulls_due) {
            self.pull_diagnostics(buffer_id, ctx);
        }
        Ok(())
    }

    /// Asks every attached server that serves diagnostics about one buffer.
    fn pull_diagnostics(&mut self, buffer_id: BufferId, ctx: &mut dyn KeydoContext) {
        let Some(tracked) = self.tracked.get(&buffer_id) else {
            return;
        };
        let uri = tracked.uri.clone();
        let path = tracked.path.clone();
        let servers: Vec<Attached> = tracked.servers.clone();
        let dispatch = ctx.dispatch().clone();
        for attached in servers {
            if !self.capabilities.get(&attached).is_some_and(|caps| caps.pull_diagnostics) {
                continue;
            }
            // The namespace this server files pulled diagnostics under, so its own analysis
            // and the `cargo check` output it pushes stay two sets rather than one that keeps
            // overwriting itself.
            let provider = Provider::pulled_from(
                &attached.name,
                self.capabilities
                    .get(&attached)
                    .and_then(|caps| caps.diagnostic_identifier.clone()),
            );
            let previous = self.result_ids.get(&(attached.clone(), path.clone())).cloned();
            let mut params = serde_json::json!({ "textDocument": { "uri": uri } });
            if let Some(previous) = previous {
                params["previousResultId"] = serde_json::Value::String(previous);
            }
            let dispatch = dispatch.clone();
            let server = attached.name.clone();
            let root = attached.root.clone();
            let path = path.clone();
            self.servers.request(
                &attached.name,
                &attached.root,
                "textDocument/diagnostic",
                params,
                Box::new(move |answer| {
                    let result = match answer {
                        Ok(result) => result,
                        // Asked again at the next quiet moment. A server busy indexing
                        // refuses like this for as long as it is busy, and the buffer was
                        // taken off the due list to ask — so dropping it here is how an edit
                        // made during a load ends up with no diagnostics at all.
                        Err(failure) if failure.worth_asking_again() => {
                            tracing::debug!(%server, "diagnostics refused for now: {failure}");
                            dispatch.dispatch_event::<DiagnosticsStale>(StaleDiagnostics {
                                server,
                                root,
                            });
                            return;
                        }
                        Err(RequestFailed::Cancelled) => return,
                        Err(failure) => {
                            tracing::warn!(%server, "diagnostics failed: {failure}");
                            return;
                        }
                    };
                    let Some(report) = diagnostic::Report::from_wire(&result) else { return };
                    dispatch.dispatch_event::<DiagnosticsReported>(ReportedDiagnostics {
                        provider,
                        path,
                        buffer_id,
                        report,
                    });
                }),
            );
        }
    }

    /// Folds a pulled report into the marks, the same as a pushed publish.
    fn on_diagnostics_reported(
        &mut self,
        reported: &ReportedDiagnostics,
        ctx: &mut dyn KeydoContext,
    ) -> PluginResult {
        let attached = self
            .tracked
            .values()
            .filter(|tracked| tracked.path == reported.path)
            .flat_map(|tracked| tracked.servers.iter())
            .find(|attached| attached.name == reported.provider.server)
            .cloned();
        if let Some(attached) = attached {
            let key = (attached, reported.path.clone());
            match reported.report.result_id() {
                Some(result_id) => {
                    self.result_ids.insert(key, result_id.to_string());
                }
                // This report supersedes whatever the stored id described, and naming that id
                // again would ask the server to compare against something it has replaced.
                None => {
                    self.result_ids.remove(&key);
                }
            }
        }

        let diagnostic::Report::Full { diagnostics, .. } = &reported.report else {
            // "Unchanged": what is on screen is still right.
            return Ok(());
        };
        self.published
            .entry(reported.path.clone())
            .or_default()
            .insert(reported.provider.clone(), diagnostics.clone());
        let Some(buffer_arc) = ctx.buffers().get(reported.buffer_id) else {
            return Ok(());
        };
        let resolved = apply_diagnostics(&mut buffer_arc.write(), &reported.provider, diagnostics);
        tracing::debug!(
            server = %reported.provider.server,
            "{} of {} diagnostics resolved into marks",
            resolved,
            diagnostics.len()
        );
        Ok(())
    }

    /// Re-asks a server that said its answers may have gone stale.
    fn on_diagnostics_stale(
        &mut self,
        stale: &StaleDiagnostics,
        _ctx: &mut dyn KeydoContext,
    ) -> PluginResult {
        let attached = Attached { name: stale.server.clone(), root: stale.root.clone() };
        // Every buffer this server holds, at the next quiet moment rather than right now: a
        // refresh often arrives in a burst as a build finishes.
        let due: Vec<BufferId> = self
            .tracked
            .iter()
            .filter(|(_, tracked)| tracked.servers.contains(&attached))
            .map(|(buffer_id, _)| *buffer_id)
            .collect();
        // What the server compared against is gone, so ask for everything afresh.
        self.result_ids.retain(|(server, _), _| *server != attached);
        self.pulls_due.extend(due);
        Ok(())
    }

    /// Lets go of a closed window's panel.
    fn on_window_closed(
        &mut self,
        window_id: &WindowId,
        _ctx: &mut dyn KeydoContext,
    ) -> PluginResult {
        self.hover_panels.remove(window_id);
        self.windows.remove(window_id);
        Ok(())
    }

    /// Starts the loading animation when a server changes state, if it is not already running.
    fn on_status_changed(&mut self, _payload: &(), ctx: &mut dyn KeydoContext) -> PluginResult {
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
        self.windows.insert(*window_id);
        Ok(())
    }

    /// Every buffer holding this file. The same file can be open more than once — a split, or
    /// a picker preview left behind — and a diagnostic belongs in all of them.
    fn buffers_for_path(&self, path: &Path) -> Vec<BufferId> {
        self.tracked.iter().filter(|(_, tracked)| tracked.path == path).map(|(id, _)| *id).collect()
    }
}

/// Whether a publish describes text the buffer no longer has.
///
/// A server that does not echo the version leaves nothing to compare, and its answer is taken:
/// refusing everything from such a server would mean showing nothing at all.
fn is_stale(buffer: &keydo_core::buffer::core::Buffer, published: Option<i64>) -> bool {
    let Some(published) = published else {
        return false;
    };
    published < buffer.history.mutation_epoch() as i64
}

/// Resolves `diagnostics` against the buffer's current text and replaces `provider`'s marks
/// with them, leaving every other stream's marks alone. Returns how many resolved: a range
/// naming a line the buffer no longer has is stale past saving, and is dropped rather than
/// clamped.
fn apply_diagnostics(
    buffer: &mut keydo_core::buffer::core::Buffer,
    provider: &Provider,
    diagnostics: &[WireDiagnostic],
) -> usize {
    let rope = buffer.rope.clone();
    let text = rope.slice(..);

    let mut resolved = Vec::with_capacity(diagnostics.len());
    for wire in diagnostics {
        let Some(chars) = position::range_to_chars(text, wire.range) else {
            continue;
        };
        resolved.push((
            Range { start: chars.start, end: chars.end },
            Diagnostic::from_wire(wire.clone(), provider),
        ));
    }

    let count = resolved.len();
    let tree = buffer.marks.get_mut::<Diagnostics>();
    tree.retain(|_, diagnostic| &diagnostic.provider != provider);
    tree.extend(resolved);
    count
}

/// How many diagnostics of each severity the focused buffer holds. Zeroed rather than `None`
/// when a buffer has a server but nothing wrong with it — "no errors" is an answer.
pub fn diagnostic_counts(ctx: &keydo_core::tui::widget::ViewContext<'_>) -> Counts {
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
        let layer = registrar
            .keymaps_mut()
            .push_layer(keydo_core::keymap::LayerId::new("keydo_lsp.defaults"), 0);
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
    use ropey::Rope;

    use super::*;
    use crate::diagnostic::Severity;
    use crate::position::Position;

    fn buffer(text: &str) -> Buffer {
        Buffer::builder().from_rope("test", Rope::from_str(text)).build().expect("buffer")
    }

    fn wire(line: usize, message: &str) -> WireDiagnostic {
        WireDiagnostic {
            range: crate::position::Range {
                start: Position { line, character: 0 },
                end: Position { line, character: 3 },
            },
            severity: Some(Severity::Error),
            message: message.to_string(),
            source: None,
            code: None,
        }
    }

    fn messages(buffer: &mut Buffer) -> Vec<String> {
        let tree = buffer.marks.get_mut::<Diagnostics>();
        let ids: Vec<_> = tree.iter().map(|mark| mark.id).collect();
        ids.into_iter()
            .filter_map(|id| tree.payload(id).map(|diagnostic| diagnostic.message.clone()))
            .collect()
    }

    /// A publish computed against text the buffer has moved on from would land its squiggles
    /// at coordinates that now mean something else.
    #[test]
    fn diagnostics_for_a_version_the_buffer_has_passed_are_dropped() {
        let buffer = buffer("one\n");
        let epoch = buffer.history.mutation_epoch() as i64;

        assert!(is_stale(&buffer, Some(epoch - 1)), "older than the buffer");
        assert!(!is_stale(&buffer, Some(epoch)), "exactly what the buffer has");
        assert!(!is_stale(&buffer, Some(epoch + 1)), "newer than we know about, so not stale");
    }

    /// Plenty of servers never echo a version. Refusing everything from one would mean showing
    /// nothing at all.
    #[test]
    fn a_server_that_names_no_version_is_believed() {
        let buffer = buffer("one\n");

        assert!(!is_stale(&buffer, None));
    }

    /// The reopen case: a buffer that opens a file the server already diagnosed is handed the
    /// stored publish, because nothing on the wire will prompt another one.
    #[test]
    fn a_stored_publish_decorates_a_buffer_that_opens_later() {
        let mut buffer = buffer("one\ntwo\n");
        let stored = vec![wire(0, "first"), wire(1, "second")];

        assert_eq!(
            apply_diagnostics(&mut buffer, &Provider::pushed_by("rust-analyzer"), &stored),
            2
        );
        assert_eq!(messages(&mut buffer), ["first", "second"]);
    }

    #[test]
    fn a_publish_replaces_only_its_own_servers_marks() {
        let mut buffer = buffer("one\ntwo\n");
        apply_diagnostics(&mut buffer, &Provider::pushed_by("rust-analyzer"), &[wire(0, "rust")]);
        apply_diagnostics(&mut buffer, &Provider::pushed_by("typos"), &[wire(1, "typo")]);

        apply_diagnostics(
            &mut buffer,
            &Provider::pushed_by("rust-analyzer"),
            &[wire(0, "rust again")],
        );

        let mut found = messages(&mut buffer);
        found.sort();
        assert_eq!(found, ["rust again", "typo"]);
    }

    /// The bug this key exists for. rust-analyzer answers a pull with its own analysis and
    /// pushes what `cargo check` found, both under its own name; keyed by name alone, each
    /// arrival wiped the other and a saved file's errors lasted until the next idle pull.
    #[test]
    fn a_pull_and_a_push_from_one_server_do_not_erase_each_other() {
        // The identifier is optional, and a server that declares none is the case a key made
        // out of the server's name alone cannot tell apart from its own pushes.
        for identifier in [Some("rust-analyzer".to_string()), None] {
            let mut buffer = buffer("one\ntwo\n");
            let pushed = Provider::pushed_by("rust-analyzer");
            let pulled = Provider::pulled_from("rust-analyzer", identifier.clone());

            apply_diagnostics(&mut buffer, &pushed, &[wire(0, "mismatched types")]);
            apply_diagnostics(&mut buffer, &pulled, &[wire(1, "expected i32")]);

            let mut found = messages(&mut buffer);
            found.sort();
            assert_eq!(found, ["expected i32", "mismatched types"], "{identifier:?}");

            // And each still replaces its own.
            apply_diagnostics(&mut buffer, &pulled, &[wire(1, "expected u32")]);
            let mut found = messages(&mut buffer);
            found.sort();
            assert_eq!(found, ["expected u32", "mismatched types"], "{identifier:?}");
        }
    }

    /// A publish naming a line the buffer no longer has is stale past saving. Dropping it is
    /// what keeps a diagnostic from landing on unrelated text.
    #[test]
    fn a_range_past_the_end_of_the_buffer_is_dropped() {
        let mut buffer = buffer("one\n");
        assert_eq!(
            apply_diagnostics(
                &mut buffer,
                &Provider::pushed_by("rust-analyzer"),
                &[wire(9, "gone")]
            ),
            0
        );
        assert!(messages(&mut buffer).is_empty());
    }
}
