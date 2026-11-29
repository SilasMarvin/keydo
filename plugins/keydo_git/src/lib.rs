//! Git integration: inline diff, gutter change signs, hunk navigation/reset, and a
//! configurable diff base — all read-only against the repo (via `gix`), except reset,
//! which is a plain buffer edit.

mod blame;
mod decoration;
mod diff;
mod nav;
mod pickers;
mod repo;
mod signs;
mod state;
mod statusline;
mod toggle;

use std::sync::atomic::Ordering;
use std::thread;

use keydo_core::buffer::BufferId;
use keydo_core::buffer::core::BufferSource;
use keydo_core::buffer::events::BufferEdit;
use keydo_core::buffer::events::EditedBuffer;
use keydo_core::buffer::events::FocusedBuffer;
use keydo_core::buffer::events::RefreshedBuffer;
use keydo_core::buffer::events::SavedBuffer;
use keydo_core::context::CtxMut;
use keydo_core::context::CtxScope;
use keydo_core::context::Global;
use keydo_core::event::KeydoEvent;
use keydo_core::extensions::Extensible;
use keydo_core::keymap::LayerId;
use keydo_core::plugin::Plugin;
use keydo_core::plugin::PluginRegistrar;
use keydo_core::plugin::PluginResult;
use keydo_helix_movement::EditorNormal;

// ── Public surface (used by editor configs and later phases) ────────────────
use crate::blame::BlameGutter;
pub use crate::blame::ToggleBlame;
use crate::decoration::DiffDecorationProvider;
use crate::decoration::RemovedLinesLayout;
pub use crate::diff::DiffBase;
use crate::diff::DiffHunk;
use crate::diff::diff_for_path;
pub use crate::nav::NextHunk;
pub use crate::nav::PrevHunk;
pub use crate::nav::ResetHunk;
pub use crate::pickers::BaseArgs;
use crate::pickers::changed_files::CancelChangedFiles;
use crate::pickers::changed_files::ChangedFilesMode;
use crate::pickers::changed_files::NextChangedFile;
use crate::pickers::changed_files::OpenChangedFileSelection;
pub use crate::pickers::changed_files::OpenChangedFiles;
use crate::pickers::changed_files::PrevChangedFile;
use crate::pickers::hunks::CancelHunks;
use crate::pickers::hunks::HunksMode;
use crate::pickers::hunks::NextHunkItem;
use crate::pickers::hunks::OpenHunkSelection;
pub use crate::pickers::hunks::OpenHunks;
use crate::pickers::hunks::PrevHunkItem;
use crate::repo::BlameLineInfo;
use crate::signs::GitSignsGutter;
use crate::state::BlameJob;
use crate::state::DiffJob;
use crate::state::GitState;
use crate::state::shared;
pub use crate::statusline::branch;
pub use crate::statusline::branch_text;
pub use crate::statusline::dirty;
pub use crate::statusline::is_dirty;
pub use crate::toggle::ToggleInlineDiff;

/// A resolved branch lookup, posted by the worker thread back onto the editor loop.
struct ResolvedBranch {
    buffer_id: BufferId,
    branch: Option<String>,
    dirty: bool,
}

/// A resolved diff, posted by the worker thread back onto the editor loop.
struct ResolvedDiff {
    buffer_id: BufferId,
    hunks: Vec<DiffHunk>,
}

/// Resolved per-line blame, posted by the worker thread back onto the editor loop.
struct ResolvedBlame {
    buffer_id: BufferId,
    blame: Vec<Option<BlameLineInfo>>,
}

/// Fired (from a worker thread) once a buffer's branch has been resolved.
struct BranchResolved;

impl KeydoEvent for BranchResolved {
    type Payload = ResolvedBranch;
    type Scope = Global;
}

/// Fired (from a worker thread) once a buffer's base-vs-buffer diff has been computed.
struct DiffResolved;

impl KeydoEvent for DiffResolved {
    type Payload = ResolvedDiff;
    type Scope = Global;
}

/// Fired (from a worker thread) once a buffer's blame has been computed.
struct BlameResolved;

impl KeydoEvent for BlameResolved {
    type Payload = ResolvedBlame;
    type Scope = Global;
}

pub struct GitPlugin;

impl Default for GitPlugin {
    fn default() -> Self {
        Self::new()
    }
}

impl GitPlugin {
    pub fn new() -> Self {
        Self
    }

    /// Refresh the branch name and request a diff.
    fn refresh(&mut self, buffer_id: &BufferId, ctx: &mut CtxMut<'_, Global>) -> PluginResult {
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

        let branch_id = *buffer_id;
        let dispatch = ctx.dispatch().clone();
        let spawned = thread::Builder::new().name("keydo.git-branch".into()).spawn(move || {
            let branch = repo::branch_for_path(&path);
            let dirty = repo::is_dirty(path.parent().unwrap_or(&path));
            dispatch.dispatch_event::<BranchResolved>(ResolvedBranch {
                buffer_id: branch_id,
                branch,
                dirty,
            });
        });
        if let Err(err) = spawned {
            tracing::error!("failed to spawn git branch thread: {err}");
        }

        request_diff(*buffer_id, ctx);
        request_blame(*buffer_id, ctx);
        Ok(())
    }

    /// Re-derive the diff after an edit.
    fn on_buffer_edited(
        &mut self,
        edit: &BufferEdit,
        ctx: &mut CtxMut<'_, Global>,
    ) -> PluginResult {
        request_diff(edit.buffer_id, ctx);
        Ok(())
    }

    /// Re-derive the diff after a disk reload.
    fn on_refreshed(&mut self, buffer_id: &BufferId, ctx: &mut CtxMut<'_, Global>) -> PluginResult {
        request_diff(*buffer_id, ctx);
        Ok(())
    }

    fn on_branch_resolved(
        &mut self,
        resolved: &ResolvedBranch,
        ctx: &mut CtxMut<'_, Global>,
    ) -> PluginResult {
        if let Some(buffer_arc) = ctx.buffers().get(resolved.buffer_id) {
            // Read-modify-write: `hunks` may already be cached, so mutate only these fields.
            let mut buffer = buffer_arc.write();
            let state = buffer.extensions_mut().get_or_default::<GitState>();
            state.branch = resolved.branch.clone();
            state.dirty = resolved.dirty;
        }
        Ok(())
    }

    fn on_diff_resolved(
        &mut self,
        resolved: &ResolvedDiff,
        ctx: &mut CtxMut<'_, Global>,
    ) -> PluginResult {
        let Some(buffer_arc) = ctx.buffers().get(resolved.buffer_id) else {
            return Ok(());
        };
        // Cache the result; if edits landed while the worker ran, recompute once more.
        let dirty = {
            let mut buffer = buffer_arc.write();
            buffer.extensions_mut().get_or_default::<GitState>().hunks = resolved.hunks.clone();
            let job = buffer.extensions_mut().get_or_default::<DiffJob>();
            job.in_flight = false;
            std::mem::take(&mut job.dirty)
        };
        if dirty {
            request_diff(resolved.buffer_id, ctx);
        }
        Ok(())
    }

    fn on_blame_resolved(
        &mut self,
        resolved: &ResolvedBlame,
        ctx: &mut CtxMut<'_, Global>,
    ) -> PluginResult {
        let Some(buffer_arc) = ctx.buffers().get(resolved.buffer_id) else {
            return Ok(());
        };
        let dirty = {
            let mut buffer = buffer_arc.write();
            buffer.extensions_mut().get_or_default::<GitState>().blame = resolved.blame.clone();
            let job = buffer.extensions_mut().get_or_default::<BlameJob>();
            job.in_flight = false;
            std::mem::take(&mut job.dirty)
        };
        if dirty {
            request_blame(resolved.buffer_id, ctx);
        }
        Ok(())
    }
}

/// Spawn a diff worker for one buffer, coalescing to one in flight: a request arriving
/// mid-flight just marks the job dirty, and `on_diff_resolved` re-requests once. Always
/// diffs against the index (the working surface's fixed base — see below).
pub(crate) fn request_diff<S: CtxScope>(buffer_id: BufferId, ctx: &CtxMut<'_, S>) {
    let Some(buffer_arc) = ctx.buffers().get(buffer_id) else {
        return;
    };
    let (path, rope) = {
        let mut buffer = buffer_arc.write();
        let path = match &buffer.source {
            BufferSource::File { path, .. } => path.clone(),
            BufferSource::Memory { .. } => return,
        };
        let job = buffer.extensions_mut().get_or_default::<DiffJob>();
        if job.in_flight {
            job.dirty = true;
            return;
        }
        job.in_flight = true;
        // `Rope::clone` is O(1); stringify on the worker, not here under the lock.
        (path, buffer.rope.clone())
    };

    // The always-on working surface (gutter signs + inline overlay) is pinned to the index:
    // it means "unstaged local changes", stable regardless of what base a picker is browsing.
    // The pickers carry their own base and compute their own diffs — they never re-point this.
    let dispatch = ctx.dispatch().clone();
    let spawned = thread::Builder::new().name("keydo.git-diff".into()).spawn(move || {
        let hunks = diff_for_path(&path, &rope.to_string(), &DiffBase::Index).unwrap_or_default();
        dispatch.dispatch_event::<DiffResolved>(ResolvedDiff { buffer_id, hunks });
    });
    if let Err(err) = spawned {
        tracing::error!("failed to spawn git diff thread: {err}");
        // Reset so a later request can retry rather than wedge.
        if let Some(buffer_arc) = ctx.buffers().get(buffer_id) {
            buffer_arc.write().extensions_mut().get_or_default::<DiffJob>().in_flight = false;
        }
    }
}

/// Spawn a blame worker for one buffer, if blame is currently shown. No-op when blame is
/// toggled off (blame is expensive — never compute it invisibly) or already in flight
/// (coalesced like [`request_diff`], re-run once when the worker returns).
pub(crate) fn request_blame<S: CtxScope>(buffer_id: BufferId, ctx: &CtxMut<'_, S>) {
    if !shared().blame_visible.load(Ordering::Relaxed) {
        return;
    }
    let Some(buffer_arc) = ctx.buffers().get(buffer_id) else {
        return;
    };
    let path = {
        let mut buffer = buffer_arc.write();
        let path = match &buffer.source {
            BufferSource::File { path, .. } => path.clone(),
            BufferSource::Memory { .. } => return,
        };
        let job = buffer.extensions_mut().get_or_default::<BlameJob>();
        if job.in_flight {
            job.dirty = true;
            return;
        }
        job.in_flight = true;
        path
    };

    let dispatch = ctx.dispatch().clone();
    let spawned = thread::Builder::new().name("keydo.git-blame".into()).spawn(move || {
        let blame = repo::blame_for_path(&path).unwrap_or_default();
        dispatch.dispatch_event::<BlameResolved>(ResolvedBlame { buffer_id, blame });
    });
    if let Err(err) = spawned {
        tracing::error!("failed to spawn git blame thread: {err}");
        if let Some(buffer_arc) = ctx.buffers().get(buffer_id) {
            buffer_arc.write().extensions_mut().get_or_default::<BlameJob>().in_flight = false;
        }
    }
}

/// Recompute blame for every open buffer — used when blame is toggled on.
pub(crate) fn recompute_all_blame<S: CtxScope>(ctx: &CtxMut<'_, S>) {
    let ids: Vec<BufferId> = ctx.buffers().values().iter().map(|buffer| buffer.read().id).collect();
    for id in ids {
        request_blame(id, ctx);
    }
}

impl Plugin for GitPlugin {
    fn setup(&mut self, registrar: &mut PluginRegistrar<'_, Self>) -> PluginResult {
        registrar.on::<FocusedBuffer>().call(Self::refresh);
        registrar.on::<SavedBuffer>().call(Self::refresh);
        registrar.on::<EditedBuffer>().call(Self::on_buffer_edited);
        registrar.on::<RefreshedBuffer>().call(Self::on_refreshed);
        registrar.on::<BranchResolved>().call(Self::on_branch_resolved);
        registrar.on::<DiffResolved>().call(Self::on_diff_resolved);
        registrar.on::<BlameResolved>().call(Self::on_blame_resolved);
        registrar.register_decoration(DiffDecorationProvider::new(shared()));
        registrar.register_layout(RemovedLinesLayout::new(shared()));
        registrar.register_gutter(GitSignsGutter::new());
        registrar.register_gutter(BlameGutter::new());

        // Default bindings under a `Leader g` git submap; override in the user keymap.
        let layer = registrar.keymaps_mut().push_layer(LayerId::new("keydo_git.defaults"), 10);
        layer.bind::<EditorNormal>().action::<ToggleInlineDiff>().keys("Leader g d");
        layer.bind::<EditorNormal>().action::<NextHunk>().keys("Leader g n");
        layer.bind::<EditorNormal>().action::<PrevHunk>().keys("Leader g p");
        layer.bind::<EditorNormal>().action::<NextHunk>().keys("] c");
        layer.bind::<EditorNormal>().action::<PrevHunk>().keys("[ c");
        layer.bind::<EditorNormal>().action::<ResetHunk>().keys("Leader g r");
        layer.bind::<EditorNormal>().action::<ToggleBlame>().keys("Leader g a");
        // Comparison pickers default to HEAD (working-tree dirty). Bind a second key with a
        // different `BaseArgs` (e.g. `branch:main`) to compare against a branch instead.
        layer
            .bind::<EditorNormal>()
            .action_with_payload::<OpenChangedFiles, _>(BaseArgs::default())
            .keys("Leader g s");
        layer
            .bind::<EditorNormal>()
            .action_with_payload::<OpenHunks, _>(BaseArgs::default())
            .keys("Leader g h");

        // Changed-files picker bindings.
        layer.bind::<ChangedFilesMode>().action::<OpenChangedFileSelection>().keys("Enter");
        layer.bind::<ChangedFilesMode>().action::<NextChangedFile>().keys("Down");
        layer.bind::<ChangedFilesMode>().action::<PrevChangedFile>().keys("Up");
        layer.bind::<ChangedFilesMode>().action::<CancelChangedFiles>().keys("Esc");

        // Hunks picker bindings.
        layer.bind::<HunksMode>().action::<OpenHunkSelection>().keys("Enter");
        layer.bind::<HunksMode>().action::<NextHunkItem>().keys("Down");
        layer.bind::<HunksMode>().action::<PrevHunkItem>().keys("Up");
        layer.bind::<HunksMode>().action::<CancelHunks>().keys("Esc");
        Ok(())
    }
}
