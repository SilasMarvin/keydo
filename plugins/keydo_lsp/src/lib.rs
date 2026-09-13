//! Language server support.
//!
//! Server results that describe positions are stored as marks, so they keep pointing at the
//! right text as the buffer is edited. Nothing is mapped forward by hand: a result is
//! resolved against the rope once, when it arrives, and the marktree carries it from there
//! until the server publishes again.

mod config;
mod courier;
mod decoration;
mod diagnostic;
mod jsonrpc;
mod position;
mod progress;
mod server;
mod status;
mod transport;
mod uri;

use std::collections::HashMap;
use std::path::Path;
use std::path::PathBuf;

use keydo_core::buffer::BufferId;
use keydo_core::buffer::core::BufferSource;
use keydo_core::buffer::events::BufferEdit;
use keydo_core::buffer::events::EditedBuffer;
use keydo_core::buffer::events::OpenedBuffer;
use keydo_core::buffer::events::SavedBuffer;
use keydo_core::context::ExecutionContext;
use keydo_core::plugin::Plugin;
use keydo_core::plugin::PluginRegistrar;
use keydo_core::plugin::PluginResult;
use keydo_stdx::range::Range;

use crate::config::Config;
use crate::courier::courier;
use crate::decoration::DiagnosticDecorationProvider;
use crate::diagnostic::Diagnostic;
use crate::diagnostic::Diagnostics;
use crate::diagnostic::DiagnosticsPublished;
use crate::diagnostic::PublishedDiagnostics;
use crate::server::Notice;
use crate::server::Servers;
use crate::status::Counts;

/// A buffer the servers have been told about, so an edit can be forwarded without going back
/// to the config or re-deriving the language.
struct Tracked {
    uri: String,
    /// The same file as `uri`, kept decoded because every publish arrives keyed by path.
    path: PathBuf,
    servers: Vec<Attached>,
}

/// One server this buffer was opened against. The root is kept because it is half the key a
/// notice is addressed by, and it is derived from the file rather than the editor's own root.
#[derive(Clone)]
struct Attached {
    name: String,
    root: PathBuf,
}

#[derive(Default)]
pub struct LspPlugin {
    config: Config,
    servers: Servers,
    tracked: HashMap<BufferId, Tracked>,
}

impl LspPlugin {
    pub fn new() -> Self {
        Self::default()
    }

    fn on_buffer_opened(
        &mut self,
        buffer_id: &BufferId,
        ctx: &mut dyn ExecutionContext,
    ) -> PluginResult {
        courier().refresh(ctx.dispatch());
        let Some(buffer_arc) = ctx.buffers().get(*buffer_id) else {
            return Ok(());
        };
        let (path, language_id, version, text) = {
            let buffer = buffer_arc.read();
            let BufferSource::File { path, .. } = &buffer.source else {
                // A scratch buffer has no URI to name, so no server can be told about it.
                return Ok(());
            };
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
        let already_open = self.buffer_for_path(&path).is_some();

        let editor_root = ctx.workspace().active_root().clone();
        let uri = uri::from_path(&path);
        let mut started = Vec::new();
        for (name, server) in configured {
            let root = server.root_for(&path, &editor_root);
            match self.servers.ensure_started(&name, &server, &root) {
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

        self.tracked.insert(*buffer_id, Tracked { uri, path, servers: started });
        Ok(())
    }

    fn on_buffer_edited(
        &mut self,
        edit: &BufferEdit,
        ctx: &mut dyn ExecutionContext,
    ) -> PluginResult {
        courier().refresh(ctx.dispatch());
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
        Ok(())
    }

    /// A save is what makes rust-analyzer run `cargo check`, so the notification is the
    /// difference between diagnostics appearing and never appearing.
    fn on_buffer_saved(
        &mut self,
        buffer_id: &BufferId,
        ctx: &mut dyn ExecutionContext,
    ) -> PluginResult {
        courier().refresh(ctx.dispatch());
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

    /// Replace this server's diagnostics for the named file. Positions resolve against the
    /// rope as it is *now*: the buffer may have moved on since the server diagnosed it, and
    /// marks take it from there.
    fn on_diagnostics_published(
        &mut self,
        published: &PublishedDiagnostics,
        ctx: &mut dyn ExecutionContext,
    ) -> PluginResult {
        courier().refresh(ctx.dispatch());
        let Some(buffer_id) = self.buffer_for_path(&published.path) else {
            // Diagnostics for a file no buffer holds — a dependency, or a closed tab.
            tracing::debug!(
                server = %published.server,
                "diagnostics for an untracked file: {}",
                published.path.display()
            );
            return Ok(());
        };
        let Some(buffer_arc) = ctx.buffers().get(buffer_id) else {
            return Ok(());
        };

        let mut buffer = buffer_arc.write();
        let rope = buffer.rope.clone();
        let text = rope.slice(..);

        let mut resolved = Vec::with_capacity(published.diagnostics.len());
        for wire in &published.diagnostics {
            // A range naming a line the buffer no longer has is stale past saving; the next
            // publish (the server has our newer version already) will replace it.
            let Some(chars) = position::range_to_chars(text, wire.range) else {
                continue;
            };
            resolved.push((
                Range { start: chars.start, end: chars.end },
                Diagnostic::from_wire(wire.clone(), &published.server),
            ));
        }

        tracing::debug!(
            server = %published.server,
            "{} of {} diagnostics resolved into marks",
            resolved.len(),
            published.diagnostics.len()
        );

        let tree = buffer.marks.get_mut::<Diagnostics>();
        tree.retain(|_, diagnostic| diagnostic.server != published.server);
        tree.extend(resolved);
        Ok(())
    }

    fn buffer_for_path(&self, path: &Path) -> Option<BufferId> {
        self.tracked.iter().find(|(_, tracked)| tracked.path == path).map(|(id, _)| *id)
    }
}

/// Language-server state for a statusline segment, or `None` when no server is running. Reads
/// as just the server's name once it is ready, and says what it is doing until then:
/// `rust-analyzer: indexing 42%`.
pub fn server_status_text(_ctx: &keydo_core::tui::widget::ViewContext<'_>) -> Option<String> {
    status::status_text()
}

/// How many diagnostics of each severity the focused buffer holds. Zeroed rather than `None`
/// when a buffer has a server but nothing wrong with it — "no errors" is an answer.
pub fn diagnostic_counts(ctx: &keydo_core::tui::widget::ViewContext<'_>) -> Counts {
    status::counts_for(ctx)
}

impl Plugin for LspPlugin {
    fn setup(&mut self, registrar: &mut PluginRegistrar<'_, Self>) -> PluginResult {
        self.config = Config::load()?;
        registrar.on::<OpenedBuffer>().call(Self::on_buffer_opened);
        registrar.on::<EditedBuffer>().call(Self::on_buffer_edited);
        registrar.on::<SavedBuffer>().call(Self::on_buffer_saved);
        registrar.on::<DiagnosticsPublished>().call(Self::on_diagnostics_published);
        registrar.register_decoration(DiagnosticDecorationProvider);
        Ok(())
    }
}
