//! Git integration.

use std::path::Path;
use std::thread;

use keydo_core::buffer::BufferId;
use keydo_core::buffer::core::BufferSource;
use keydo_core::buffer::events::FocusedBuffer;
use keydo_core::buffer::events::SavedBuffer;
use keydo_core::context::ExecutionContext;
use keydo_core::event::KeydoEvent;
use keydo_core::extensions::Extensible;
use keydo_core::plugin::Plugin;
use keydo_core::plugin::PluginRegistrar;
use keydo_core::plugin::PluginResult;
use keydo_core::plugin::context::PluginExecutionContext;
use keydo_core::plugin::deps::ratatui::text::Line;
use keydo_core::tui::widget::RenderContext;
use keydo_status_line::Segment;

/// Per-buffer git state, cached in the buffer's extension bag.
#[derive(Default)]
struct GitState {
    branch: Option<String>,
}

/// A resolved branch lookup, posted by the worker thread back onto the editor
/// loop.
struct ResolvedBranch {
    buffer_id: BufferId,
    branch: Option<String>,
}

/// Fired (from a worker thread) once a buffer's branch has been resolved. The
/// plugin handles it on the main thread to update the cache and trigger a
/// repaint.
struct BranchResolved;

impl KeydoEvent for BranchResolved {
    type Payload = ResolvedBranch;
}

/// Resolve the short branch name for the repository containing `path`. Returns
/// `None` outside a repo or on a detached HEAD.
fn branch_for_path(path: &Path) -> Option<String> {
    let dir = path.parent().unwrap_or(path);
    let repo = gix::discover(dir).ok()?;
    let name = repo.head_name().ok()??;
    Some(name.shorten().to_string())
}

pub struct GitPlugin;

impl GitPlugin {
    pub fn new() -> Self {
        Self
    }

    fn refresh(&mut self, buffer_id: &BufferId, ctx: &mut PluginExecutionContext) -> PluginResult {
        let Some(buffer_arc) = ctx.buffers().get(*buffer_id) else {
            return Ok(());
        };
        let path = {
            let buffer = buffer_arc.read();
            match &buffer.source {
                BufferSource::File { path, .. } => path.clone(),
                BufferSource::Memory { .. } => return Ok(()),
            }
        };

        let buffer_id = *buffer_id;
        let dispatch = ctx.dispatch().clone();
        let spawned = thread::Builder::new().name("keydo.git-branch".into()).spawn(move || {
            let branch = branch_for_path(&path);
            dispatch.dispatch_event::<BranchResolved>(ResolvedBranch { buffer_id, branch });
        });
        if let Err(err) = spawned {
            tracing::error!("failed to spawn git branch thread: {err}");
        }
        Ok(())
    }

    fn on_resolved(
        &mut self,
        resolved: &ResolvedBranch,
        ctx: &mut PluginExecutionContext,
    ) -> PluginResult {
        if let Some(buffer_arc) = ctx.buffers().get(resolved.buffer_id) {
            buffer_arc
                .write()
                .extensions_mut()
                .insert(GitState { branch: resolved.branch.clone() });
        }
        Ok(())
    }
}

impl Default for GitPlugin {
    fn default() -> Self {
        Self::new()
    }
}

impl Plugin for GitPlugin {
    fn setup(&mut self, registrar: &mut PluginRegistrar<'_, Self>) -> PluginResult {
        registrar.on::<FocusedBuffer>().call(Self::refresh);
        registrar.on::<SavedBuffer>().call(Self::refresh);
        registrar.on::<BranchResolved>().call(Self::on_resolved);
        Ok(())
    }
}

/// The focused buffer's short branch name, read from the cache [`GitPlugin`]
/// maintains. `None` when there's no active buffer, the buffer is outside a repo,
/// or the branch hasn't resolved yet.
pub fn branch_text(ctx: &RenderContext<'_>) -> Option<String> {
    let buffer_id = ctx.snapshot().active_buffer_id?;
    let buffer_arc = ctx.buffers().get(buffer_id)?;
    let buffer = buffer_arc.read();
    buffer.extensions().get::<GitState>()?.branch.clone()
}

pub fn branch() -> Segment {
    Segment::new(|ctx| branch_text(ctx).map(Line::from))
}
