//! Language server support: diagnostics, hover, goto definition, find references, code
//! actions, rename, formatting, and symbol search over a file or the project.
//!
//! Every feature is an action that asks and a handler that takes the answer off an event.

mod apply;
pub mod code_action;
mod diagnostic;
pub mod format;
pub mod goto;
pub mod hover;
pub mod references;
pub mod rename;
mod servers;
mod settle;
pub mod symbol;
mod ui;
mod wire;

use std::collections::HashMap;
use std::collections::HashSet;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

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
use keydo_core::dispatch::DispatchBus;
use keydo_core::event::KeydoEvent;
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
use serde_json::Value;

use crate::code_action::CodeActionsResolved;
use crate::code_action::ParkedActions;
use crate::diagnostic::Counts;
use crate::diagnostic::DiagnosticsPublished;
use crate::diagnostic::DiagnosticsReported;
use crate::diagnostic::DiagnosticsStale;
use crate::diagnostic::decoration::DiagnosticDecorationProvider;
use crate::diagnostic::decoration::DiagnosticGutter;
use crate::format::FormattingResolved;
use crate::goto::DefinitionResolved;
use crate::goto::ParkedLocations;
use crate::hover::HoverResolved;
use crate::hover::panel::HoverPanel;
use crate::references::ReferencesResolved;
use crate::rename::RenameRequested;
use crate::rename::RenameResolved;
use crate::servers::Notice;
use crate::servers::RequestFailed;
use crate::servers::Servers;
use crate::servers::config::Config;
use crate::servers::config::ServerConfig;
use crate::servers::status;
use crate::servers::status::ServerKey;
use crate::servers::status::ServerStatusChanged;
use crate::symbol::DocumentSymbolsResolved;
use crate::ui::loading;
use crate::ui::loading::LoadingWidget;
use crate::ui::picker::Parked;
use crate::wire::capabilities::Capabilities;
use crate::wire::capabilities::Feature;
use crate::wire::capabilities::LearnedCapabilities;
use crate::wire::capabilities::ServerCapabilities;
use crate::wire::position;
use crate::wire::uri;

/// A buffer the servers have been told about.
struct TrackedBuffer {
    uri: String,
    /// The same file as `uri`, decoded: diagnostics arrive keyed by path.
    path: PathBuf,
    language_id: String,
    servers: Vec<ServerKey>,
}

/// Where the primary selection is, in the shapes the requests want.
struct Selected {
    /// The cursor as a char offset.
    offset: usize,
    /// The cursor in LSP coordinates: 0-based line, column in UTF-16 code units.
    position: position::Position,
    /// The whole selection.
    range: position::Range,
}

/// What one feature does with one server's answer. Built per server.
type OnResult = Box<dyn FnOnce(Value) + Send>;

/// A server finished with a question, answered or refused.
struct RequestSettled;

impl KeydoEvent for RequestSettled {
    type Payload = SettledRequest;
}

struct SettledRequest {
    attached: ServerKey,
    feature: Feature,
    /// Which request settled; the slot may already hold a newer id, which must not be cleared.
    id: i64,
}

#[derive(Default)]
pub struct LspPlugin {
    config: Config,
    servers: Servers,
    tracked: HashMap<BufferId, TrackedBuffer>,
    diagnostics: diagnostic::Tracker,
    /// Times the moment the editing stops.
    settling: settle::Settling,
    /// The request id each server is still working on, per feature; a second supersedes it.
    in_flight: HashMap<(ServerKey, Feature), i64>,
    /// The same for project searches, keyed by the search too: two can be open at once.
    in_flight_workspace_symbols: HashMap<(u64, ServerKey), i64>,
    references: Parked<ParkedLocations>,
    /// Peeked rather than claimed: the offers must still be here when a row is chosen.
    code_actions: Parked<ParkedActions>,
    document_symbols: Parked<Vec<symbol::Symbol>>,
    /// Where the open project searches put their results.
    workspace_symbol_results: symbol::Results,
    /// Numbers the next project search.
    next_search: u64,
    /// One entry per open window; read it through [`LspPlugin::windows`] rather than its keys.
    hover_panels: HashMap<WindowId, RenderHandle<HoverPanel>>,
    /// What each running server said it can do.
    capabilities: HashMap<ServerKey, Capabilities>,
    /// The servers that have reported themselves ready, so becoming ready is noticed once.
    ready: HashSet<ServerKey>,
    /// Whether the loading animation is already running; one ticker drives every window.
    ticking: Arc<AtomicBool>,
}

impl LspPlugin {
    pub fn new() -> Self {
        Self::default()
    }

    /// Marks this buffer due and restarts the wait for the typing to stop.
    fn diagnostics_due(&mut self, buffer_id: BufferId, ctx: &mut dyn ExecutionContext) {
        self.diagnostics.due(buffer_id);
        self.settling.arm(ctx.dispatch());
    }

    /// Asks everything marked due, unless newer editing has already superseded this wait.
    fn on_settled(&mut self, generation: &u64, ctx: &mut dyn ExecutionContext) -> PluginResult {
        if self.settling.is_current(*generation) {
            self.pull_due_diagnostics(ctx);
        }
        Ok(())
    }

    fn on_buffer_opened(
        &mut self,
        buffer_id: &BufferId,
        ctx: &mut dyn ExecutionContext,
    ) -> PluginResult {
        let Some(buffer_arc) = ctx.buffers().get(*buffer_id) else {
            return Ok(());
        };
        let (path, language_id, version, text) = {
            let buffer = buffer_arc.read();
            let BufferSource::File { path, load } = &buffer.source else {
                // A scratch buffer has no URI to name.
                return Ok(());
            };
            // The client's text is the server's truth for a URI, so a partial load is not sent.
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

        // Servers report diagnostics against their own canonical path.
        let path = path.canonicalize().unwrap_or(path);
        // A file the servers already hold must not be announced twice.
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

        // Servers do not republish for a document they already hold.
        for (provider, diagnostics) in self.diagnostics.stored(&path) {
            diagnostic::apply(&mut buffer_arc.write(), provider, diagnostics);
        }

        self.tracked.insert(*buffer_id, TrackedBuffer { uri, path, language_id, servers: started });
        // A pull-model server says nothing until asked.
        self.diagnostics_due(*buffer_id, ctx);
        Ok(())
    }

    /// Tells the servers a file is gone once the last buffer holding it closes.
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
            if !self.tracked.values().any(|tracked| tracked.servers.contains(attached)) {
                tracing::info!(server = %attached.name, "last document closed; winding down");
                self.servers.shutdown(attached);
                self.forget(attached);
            }
        }
        Ok(())
    }

    /// Drops everything held on behalf of a server that is no longer there.
    fn forget(&mut self, attached: &ServerKey) {
        self.capabilities.remove(attached);
        self.ready.remove(attached);
        self.diagnostics.forget_comparisons(attached);
        self.in_flight.retain(|(server, _), _| server != attached);
        self.in_flight_workspace_symbols.retain(|(_, server), _| server != attached);
    }

    /// Tells a server that has just started about the documents that were already open.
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

    fn on_buffer_edited(
        &mut self,
        edit: &BufferEdit,
        ctx: &mut dyn ExecutionContext,
    ) -> PluginResult {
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
        self.diagnostics_due(edit.buffer_id, ctx);
        Ok(())
    }

    /// Tells the servers what a buffer now holds after it was reloaded from disk.
    fn on_buffer_refreshed(
        &mut self,
        buffer_id: &BufferId,
        ctx: &mut dyn ExecutionContext,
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
        // The refresh cleared every mark, and a server seeing the same text republishes nothing.
        for (provider, diagnostics) in self.diagnostics.stored(&path) {
            diagnostic::apply(&mut buffer_arc.write(), provider, diagnostics);
        }
        self.diagnostics_due(*buffer_id, ctx);
        Ok(())
    }

    /// Tells the servers the file was saved; rust-analyzer runs `cargo check` on it.
    fn on_buffer_saved(
        &mut self,
        buffer_id: &BufferId,
        _ctx: &mut dyn ExecutionContext,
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

    fn on_server_capabilities(
        &mut self,
        learned: &LearnedCapabilities,
        ctx: &mut dyn ExecutionContext,
    ) -> PluginResult {
        let attached = ServerKey { name: learned.server.clone(), root: learned.root.clone() };
        self.capabilities.insert(attached.clone(), learned.capabilities.clone());
        // Nothing this server could answer was asked before now: what it can do was unknown, so
        // every question was skipped. This is the first moment it can be asked anything.
        self.ask_again(&attached, ctx);
        Ok(())
    }

    /// Asks every server attached to `buffer_id` that offers `feature` the same question.
    ///
    /// At most one question per server per feature is in flight; a second supersedes it.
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
        // A server that offers the feature but has no connection left to carry it.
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
                        // A superseded question is not a failure.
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
            // Not sent means the connection was gone: nothing was asked, nothing will answer.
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

    /// Lets go of a question that has been answered, if it is still the one in flight.
    fn on_request_settled(&mut self, settled: &SettledRequest) -> PluginResult {
        let key = (settled.attached.clone(), settled.feature);
        if self.in_flight.get(&key) == Some(&settled.id) {
            self.in_flight.remove(&key);
        }
        Ok(())
    }

    /// Where the primary selection is in `buffer_id`, in each shape a request wants it.
    fn selected(&self, buffer_id: BufferId, ctx: &mut dyn ExecutionContext) -> Option<Selected> {
        let buffer_arc = ctx.buffers().get(buffer_id)?;
        let window = ctx.current_window()?;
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

    /// Tells the user a request failed, in the words the failure deserves.
    ///
    /// `ContentModified` and `ServerCancelled` mean "not now", so they warn rather than error.
    fn report_failure(dispatch: &DispatchBus, server: &str, failure: &RequestFailed) {
        let notification = if failure.worth_asking_again() {
            Notification::warning(format!("{server} is still busy — try again in a moment"))
        } else {
            Notification::error(failure.to_string())
        };
        dispatch.dispatch_event::<UserNotification>(notification);
    }

    /// Whether any running server offers `feature`.
    fn any_server_offers(&self, feature: Feature) -> bool {
        self.capabilities.values().any(|caps| feature.offered_by(caps))
    }

    /// Whether `attached` said it does `feature`. A server still starting has said nothing.
    fn offers(&self, attached: &ServerKey, feature: Feature) -> bool {
        self.capabilities.get(attached).is_some_and(|caps| feature.offered_by(caps))
    }

    /// Lets go of a closed window's panel.
    fn on_window_closed(&mut self, window_id: &WindowId) -> PluginResult {
        self.hover_panels.remove(window_id);
        Ok(())
    }

    /// Lets go of servers that have gone, and starts the loading animation if one needs it.
    fn on_status_changed(&mut self, _payload: &(), ctx: &mut dyn ExecutionContext) -> PluginResult {
        let gone: Vec<ServerKey> = self
            .capabilities
            .keys()
            .filter(|attached| !status::server_states().is_running(attached))
            .cloned()
            .collect();
        for attached in gone {
            tracing::debug!(server = %attached.name, "no longer running; forgetting what it said");
            self.forget(&attached);
        }
        // A server refuses everything while it indexes; becoming ready is when to ask again.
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

    /// Puts this window's loading indicator and hover panel in place. One of each per window.
    fn on_window_opened(
        &mut self,
        window_id: &WindowId,
        ctx: &mut dyn ExecutionContext,
    ) -> PluginResult {
        let Some(mut window) = ctx.window(*window_id) else {
            tracing::error!(window_id, "no window to mount the LSP panels into");
            return Ok(());
        };
        // Render-only: it draws from the shared server states and repaints on a timer.
        window.add_floating_render_only(LoadingWidget::new(), 240);

        let hover = window.add_floating_render_only(HoverPanel::new(), 245);
        self.hover_panels.insert(*window_id, hover);
        Ok(())
    }

    /// The windows this plugin is loaded into.
    pub(crate) fn windows(&self) -> impl Iterator<Item = WindowId> + '_ {
        self.hover_panels.keys().copied()
    }

    /// Every buffer holding this file; the same file can be open more than once.
    fn buffers_for_path(&self, path: &Path) -> Vec<BufferId> {
        self.tracked.iter().filter(|(_, tracked)| tracked.path == path).map(|(id, _)| *id).collect()
    }
}

/// Diagnostic counts for the focused buffer; zeroed rather than `None` when it is clean.
pub fn diagnostic_counts(ctx: &ViewContext<'_>) -> Counts {
    diagnostic::counts_for(ctx)
}

impl Plugin for LspPlugin {
    type Requires = keydo_core::requires![];

    fn setup(&mut self, registrar: &mut PluginRegistrar<'_, Self>) -> PluginResult {
        self.config = Config::load()?;

        registrar.on::<WindowOpened>().call(Self::on_window_opened);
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
        registrar.on::<settle::Settled>().call(Self::on_settled);

        registrar.register_decoration(DiagnosticDecorationProvider);
        registrar.register_gutter(DiagnosticGutter);

        // The prompt's and the pickers' own keys.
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

        // One mode serves both symbol searches.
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
    use keydo_core::dispatch::DispatchMessage;
    use keydo_core::dispatch::DispatchSink;
    use ropey::Rope;
    use tokio::sync::mpsc::UnboundedReceiver;

    use super::*;
    use crate::servers::Outbound;

    /// A bus that goes nowhere.
    struct Silent;

    impl DispatchSink for Silent {
        fn dispatch(&self, _message: DispatchMessage) {}
    }

    fn key(name: &str) -> ServerKey {
        ServerKey { name: name.into(), root: PathBuf::from("/work") }
    }

    /// Tracks `path` in `buffer_id` against `servers`, the way a `didOpen` would have.
    fn track(plugin: &mut LspPlugin, buffer_id: BufferId, path: &str, servers: Vec<ServerKey>) {
        let path = PathBuf::from(path);
        plugin.tracked.insert(
            buffer_id,
            TrackedBuffer { uri: uri::from_path(&path), path, language_id: "rust".into(), servers },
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

    /// A buffer's path is whatever it was opened with. Reached through a symlinked directory
    /// that is not the canonical spelling, and comparing the two as strings finds nothing — so
    /// the file moves on disk and the buffer keeps saving to where it used to be.
    #[test]
    fn a_renamed_file_is_found_through_a_symlink() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let real = dir.path().join("real");
        std::fs::create_dir(&real).expect("the real dir");
        std::fs::write(real.join("foo.rs"), "fn main() {}\n").expect("the file");
        let link = dir.path().join("link");
        std::os::unix::fs::symlink(&real, &link).expect("a symlink");

        // Opened through the link, tracked under the canonical path, as the editor does it.
        let buffers = Arc::new(BufferStore::new());
        let buffer = Buffer::from_rope_with_source(
            BufferSource::File { path: link.join("foo.rs"), load: FileLoad::Complete },
            Rope::from_str("fn main() {}\n"),
            None,
        );
        let buffer_id = buffer.id;
        let handle = buffers.insert(buffer);
        let canonical_from = real.join("foo.rs").canonicalize().expect("it exists");

        let mut plugin = LspPlugin::default();
        let mut received = plugin.servers.connect(key("rust-analyzer"));
        track(
            &mut plugin,
            buffer_id,
            canonical_from.to_str().expect("utf-8"),
            vec![key("rust-analyzer")],
        );

        let to = real.join("bar.rs");
        std::fs::rename(&canonical_from, &to).expect("the rename");
        plugin.reopen_renamed(&canonical_from, &to, &buffers, &DispatchBus::new(Arc::new(Silent)));

        let canonical_to = to.canonicalize().expect("it exists now");
        assert_eq!(
            plugin.tracked.get(&buffer_id).expect("still tracked").path,
            canonical_to,
            "the plugin followed the file"
        );
        let buffer = buffers.get_from_handle(&handle);
        assert!(
            matches!(&buffer.read().source, BufferSource::File { path, .. } if *path == canonical_to),
            "and so did the buffer, which is what stops it saving to the old name"
        );
        assert_eq!(
            notices(&mut received).len(),
            2,
            "closed under one name, opened under the other"
        );
    }

    /// Both ends have to be told: the server names the document by URI, the buffer by path.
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

        plugin.reopen_renamed(
            Path::new("/work/foo.rs"),
            Path::new("/work/bar.rs"),
            &buffers,
            &DispatchBus::new(Arc::new(Silent)),
        );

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
