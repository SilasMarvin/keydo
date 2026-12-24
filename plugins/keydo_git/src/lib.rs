//! Git integration: inline diff, gutter change signs, hunk navigation/reset, and a
//! configurable diff base — all read-only against the repo (via `gix`), except reset,
//! which is a plain buffer edit.

mod blame;
mod decoration;
mod diff;
mod inline_diff;
mod nav;
mod pickers;
mod repo;
mod signs;
mod state;
mod statusline;

use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::thread;

use keydo_core::buffer::BufferId;
use keydo_core::buffer::events::BufferEdit;
use keydo_core::buffer::events::BufferEdited;
use keydo_core::buffer::events::BufferFocused;
use keydo_core::buffer::events::BufferRefreshed;
use keydo_core::buffer::events::BufferSaved;
use keydo_core::context::CtxMut;
use keydo_core::context::Global;
use keydo_core::event::Event;
use keydo_core::extensions::Extensible;
use keydo_core::plugin::Plugin;
use keydo_core::plugin::registrar::PluginRegistrar;
use keydo_core_actions::CoreActionsPlugin;
use keydo_helix_movement::EditorNormal;
use keydo_stdx::error::with_causes;

// ── Public surface (used by editor configs and later phases) ────────────────
use crate::blame::BlameGutter;
pub use crate::blame::ToggleBlame;
use crate::decoration::DiffDecorationProvider;
use crate::decoration::RemovedLinesLayout;
pub use crate::diff::DiffBase;
use crate::diff::DiffHunk;
use crate::diff::diff_for_path;
pub use crate::inline_diff::ToggleInlineDiff;
pub use crate::nav::GotoNextHunk;
pub use crate::nav::GotoPrevHunk;
pub use crate::nav::ResetHunk;
pub use crate::pickers::BaseArgs;
use crate::pickers::changed_files::CancelChangedFiles;
use crate::pickers::changed_files::ChangedFilesMode;
use crate::pickers::changed_files::NextChangedFileItem;
pub use crate::pickers::changed_files::OpenChangedFiles;
use crate::pickers::changed_files::OpenSelectedChangedFile;
use crate::pickers::changed_files::PrevChangedFileItem;
use crate::pickers::hunks::CancelHunks;
use crate::pickers::hunks::HunksMode;
use crate::pickers::hunks::NextHunkItem;
pub use crate::pickers::hunks::OpenHunks;
use crate::pickers::hunks::OpenSelectedHunk;
use crate::pickers::hunks::PrevHunkItem;
use crate::repo::BlameLineInfo;
use crate::signs::GitSignsGutter;
use crate::state::BlameJob;
use crate::state::DiffJob;
use crate::state::GitShared;
use crate::state::GitState;
pub use crate::statusline::branch;
pub use crate::statusline::branch_text;
pub use crate::statusline::dirty;
pub use crate::statusline::is_dirty;

/// A resolved branch lookup, posted by the worker thread back onto the editor loop.
struct ResolvedBranch {
    buffer_id: BufferId,
    path: PathBuf,
    branch: Option<String>,
    dirty: bool,
}

/// A resolved diff, posted by the worker thread back onto the editor loop.
struct ResolvedDiff {
    buffer_id: BufferId,
    path: PathBuf,
    hunks: Vec<DiffHunk>,
}

/// Resolved per-line blame, posted by the worker thread back onto the editor loop.
struct ResolvedBlame {
    buffer_id: BufferId,
    path: PathBuf,
    blame: Vec<Option<BlameLineInfo>>,
}

/// Fired (from a worker thread) once a buffer's branch has been resolved.
struct BranchResolved;

impl Event for BranchResolved {
    type Payload = ResolvedBranch;
    type Scope = Global;
}

/// Fired (from a worker thread) once a buffer's base-vs-buffer diff has been computed.
struct DiffResolved;

impl Event for DiffResolved {
    type Payload = ResolvedDiff;
    type Scope = Global;
}

/// Fired (from a worker thread) once a buffer's blame has been computed.
struct BlameResolved;

impl Event for BlameResolved {
    type Payload = ResolvedBlame;
    type Scope = Global;
}

pub struct GitPlugin {
    shared: Arc<GitShared>,
}

impl Default for GitPlugin {
    fn default() -> Self {
        Self::new()
    }
}

impl GitPlugin {
    pub fn new() -> Self {
        Self { shared: Arc::default() }
    }

    /// Spawn a blame worker for one buffer, if blame is currently shown. No-op when blame is
    /// turned off (blame is expensive — never compute it invisibly) or already in flight
    /// (coalesced like [`request_diff`], re-run once when the worker returns).
    fn request_blame(&self, buffer_id: BufferId, ctx: &CtxMut<'_, Global>) {
        if !self.shared.blame_visible.load(Ordering::Relaxed) {
            return;
        }
        let Some(buffer_arc) = ctx.buffers().get(buffer_id) else {
            return;
        };
        let path = {
            let mut buffer = buffer_arc.write();
            let Some(path) = buffer.source().path().map(Path::to_path_buf) else { return };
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
            dispatch.dispatch_event::<BlameResolved>(ResolvedBlame { buffer_id, path, blame });
        });
        if let Err(err) = spawned {
            tracing::error!("Could not spawn git blame thread: {}", with_causes(&err));
            if let Some(buffer_arc) = ctx.buffers().get(buffer_id) {
                buffer_arc.write().extensions_mut().get_or_default::<BlameJob>().in_flight = false;
            }
        }
    }

    /// Recompute blame for every open buffer — used when blame is turned on.
    pub(crate) fn recompute_all_blame(&self, ctx: &CtxMut<'_, Global>) {
        let ids: Vec<BufferId> =
            ctx.buffers().values().iter().map(|buffer| buffer.read().id()).collect();
        for id in ids {
            self.request_blame(id, ctx);
        }
    }

    /// Refresh the branch name and request a diff.
    fn refresh(
        &mut self,
        buffer_id: &BufferId,
        ctx: &mut CtxMut<'_, Global>,
    ) -> anyhow::Result<()> {
        let Some(buffer_arc) = ctx.buffers().get(*buffer_id) else {
            return Ok(());
        };
        let path = {
            let mut buffer = buffer_arc.write();
            let Some(path) = buffer.source().path().map(Path::to_owned) else { return Ok(()) };
            let state = buffer.extensions_mut().get_or_default::<GitState>();
            if state.path != path {
                *state = GitState { path: path.clone(), ..GitState::default() };
            }
            path
        };

        let branch_id = *buffer_id;
        let dispatch = ctx.dispatch().clone();
        let spawned = thread::Builder::new().name("keydo.git-branch".into()).spawn(move || {
            let branch = repo::branch_for_path(&path);
            let dirty = repo::is_dirty(path.parent().unwrap_or(&path));
            dispatch.dispatch_event::<BranchResolved>(ResolvedBranch {
                buffer_id: branch_id,
                path,
                branch,
                dirty,
            });
        });
        if let Err(err) = spawned {
            tracing::error!("Could not spawn git branch thread: {}", with_causes(&err));
        }

        request_diff(*buffer_id, ctx);
        self.request_blame(*buffer_id, ctx);
        Ok(())
    }

    /// Re-derive the diff after an edit.
    fn on_buffer_edited(
        &mut self,
        edit: &BufferEdit,
        ctx: &mut CtxMut<'_, Global>,
    ) -> anyhow::Result<()> {
        request_diff(edit.buffer_id, ctx);
        Ok(())
    }

    /// Re-derive the diff after a disk reload.
    fn on_refreshed(
        &mut self,
        buffer_id: &BufferId,
        ctx: &mut CtxMut<'_, Global>,
    ) -> anyhow::Result<()> {
        request_diff(*buffer_id, ctx);
        Ok(())
    }

    fn on_branch_resolved(
        &mut self,
        resolved: &ResolvedBranch,
        ctx: &mut CtxMut<'_, Global>,
    ) -> anyhow::Result<()> {
        if let Some(buffer_arc) = ctx.buffers().get(resolved.buffer_id) {
            // Read-modify-write: `hunks` may already be cached, so mutate only these fields.
            let mut buffer = buffer_arc.write();
            if buffer.source().path() != Some(&resolved.path) {
                return Ok(());
            }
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
    ) -> anyhow::Result<()> {
        let Some(buffer_arc) = ctx.buffers().get(resolved.buffer_id) else {
            return Ok(());
        };
        // Cache the result; if edits landed while the worker ran, recompute once more.
        let dirty = {
            let mut buffer = buffer_arc.write();
            if buffer.source().path() == Some(&resolved.path) {
                buffer.extensions_mut().get_or_default::<GitState>().hunks = resolved.hunks.clone();
            }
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
    ) -> anyhow::Result<()> {
        let Some(buffer_arc) = ctx.buffers().get(resolved.buffer_id) else {
            return Ok(());
        };
        let dirty = {
            let mut buffer = buffer_arc.write();
            if buffer.source().path() == Some(&resolved.path) {
                buffer.extensions_mut().get_or_default::<GitState>().blame = resolved.blame.clone();
            }
            let job = buffer.extensions_mut().get_or_default::<BlameJob>();
            job.in_flight = false;
            std::mem::take(&mut job.dirty)
        };
        if dirty {
            self.request_blame(resolved.buffer_id, ctx);
        }
        Ok(())
    }
}

/// Spawn a diff worker for one buffer, coalescing to one in flight: a request arriving
/// mid-flight just marks the job dirty, and `on_diff_resolved` re-requests once. Always
/// diffs against the index (the working surface's fixed base — see below).
pub(crate) fn request_diff(buffer_id: BufferId, ctx: &CtxMut<'_, Global>) {
    let Some(buffer_arc) = ctx.buffers().get(buffer_id) else {
        return;
    };
    let (path, rope) = {
        let mut buffer = buffer_arc.write();
        let Some(path) = buffer.source().path().map(Path::to_path_buf) else { return };
        let job = buffer.extensions_mut().get_or_default::<DiffJob>();
        if job.in_flight {
            job.dirty = true;
            return;
        }
        job.in_flight = true;
        // `Rope::clone` is O(1); stringify on the worker, not here under the lock.
        (path, buffer.rope().clone())
    };

    // The always-on working surface (gutter signs + inline overlay) is pinned to the index:
    // it means "unstaged local changes", stable regardless of what base a picker is browsing.
    // The pickers carry their own base and compute their own diffs — they never re-point this.
    let dispatch = ctx.dispatch().clone();
    let spawned = thread::Builder::new().name("keydo.git-diff".into()).spawn(move || {
        let hunks = diff_for_path(&path, &rope.to_string(), &DiffBase::Index).unwrap_or_default();
        dispatch.dispatch_event::<DiffResolved>(ResolvedDiff { buffer_id, path, hunks });
    });
    if let Err(err) = spawned {
        tracing::error!("Could not spawn git diff thread: {}", with_causes(&err));
        // Reset so a later request can retry rather than wedge.
        if let Some(buffer_arc) = ctx.buffers().get(buffer_id) {
            buffer_arc.write().extensions_mut().get_or_default::<DiffJob>().in_flight = false;
        }
    }
}

impl Plugin for GitPlugin {
    type Requires = (CoreActionsPlugin,);

    fn setup(&mut self, registrar: &mut PluginRegistrar<'_, Self>) -> anyhow::Result<()> {
        registrar
            .on::<BufferFocused>()
            .call(|git, buffer_id, ctx| git.refresh(buffer_id, &mut ctx.global_mut()));
        registrar.on::<BufferSaved>().call(|git, saved, ctx| {
            if ctx.buffers().get(saved.buffer_id).is_some_and(|b| saved.is_current(&b.read())) {
                git.refresh(&saved.buffer_id, ctx)?;
            }
            Ok(())
        });
        registrar.on::<BufferEdited>().call(Self::on_buffer_edited);
        registrar.on::<BufferRefreshed>().call(Self::on_refreshed);
        registrar.on::<BranchResolved>().call(Self::on_branch_resolved);
        registrar.on::<DiffResolved>().call(Self::on_diff_resolved);
        registrar.on::<BlameResolved>().call(Self::on_blame_resolved);
        let shared = &self.shared;
        registrar.register_decoration("git.diff", DiffDecorationProvider::new(Arc::clone(shared)));
        registrar.register_layout("git.removed_lines", RemovedLinesLayout::new(Arc::clone(shared)));
        registrar.register_gutter("git.signs", GitSignsGutter::new());
        registrar.register_gutter("git.blame", BlameGutter::new(Arc::clone(shared)));

        let layer = registrar.default_keys();
        let mut git = layer.group::<EditorNormal>("Leader g").title("Git");
        git.action::<ToggleInlineDiff>().keys("d");
        git.action::<GotoNextHunk>().keys("n");
        git.action::<GotoPrevHunk>().keys("p");
        git.action::<ResetHunk>().keys("r");
        git.action::<ToggleBlame>().keys("a");
        // Comparison pickers default to HEAD (working-tree dirty). Bind a second key with a
        // different `BaseArgs` (e.g. `branch:main`) to compare against a branch instead.
        git.action_with::<OpenChangedFiles>(BaseArgs::default()).keys("s");
        git.action_with::<OpenHunks>(BaseArgs::default()).keys("h");

        layer.bind::<EditorNormal>().action::<GotoNextHunk>().keys("] g");
        layer.bind::<EditorNormal>().action::<GotoPrevHunk>().keys("[ g");

        // Changed-files picker bindings.
        layer.bind::<ChangedFilesMode>().action::<OpenSelectedChangedFile>().keys("Enter");
        layer.bind::<ChangedFilesMode>().action::<NextChangedFileItem>().keys("Down");
        layer.bind::<ChangedFilesMode>().action::<PrevChangedFileItem>().keys("Up");
        layer.bind::<ChangedFilesMode>().action::<CancelChangedFiles>().keys("Esc");

        // Hunks picker bindings.
        layer.bind::<HunksMode>().action::<OpenSelectedHunk>().keys("Enter");
        layer.bind::<HunksMode>().action::<NextHunkItem>().keys("Down");
        layer.bind::<HunksMode>().action::<PrevHunkItem>().keys("Up");
        layer.bind::<HunksMode>().action::<CancelHunks>().keys("Esc");
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use keydo_core::action::Switch;
    use keydo_core::buffer::core::Buffer;
    use keydo_core::config::EditorConfig;
    use keydo_core::test::engine;
    use keydo_core::test::engine::NoopDispatchSink;
    use keydo_core::test::engine::Stage;

    use super::*;

    #[test]
    fn a_late_branch_lookup_cannot_replace_the_branch_for_a_new_path() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("before");
        let buffer = Buffer::builder().from_file(path.clone()).build().unwrap();
        let mut stage =
            Stage::new(engine::env(EditorConfig::default()), buffer, Arc::new(NoopDispatchSink));
        let buffer_id = stage.buffer().id();
        let new = dir.path().join("after");
        let mut git = GitPlugin::new();
        stage.handle_windowless(|ctx| {
            ctx.retarget_buffers(&[(buffer_id, new.clone())]);
            for (path, branch) in [(new, "current"), (path, "stale")] {
                let result =
                    ResolvedBranch { buffer_id, path, branch: Some(branch.into()), dirty: false };
                git.on_branch_resolved(&result, ctx).unwrap();
            }
        });
        assert_eq!(stage.read_only(branch_text).as_deref(), Some("current"));
    }

    #[test]
    fn blame_is_switched_on_and_off_or_toggled() {
        let buffer = Buffer::builder().from_rope("notes", "one\n".into()).build().unwrap();
        let mut stage =
            Stage::new(engine::env(EditorConfig::default()), buffer, Arc::new(NoopDispatchSink));
        let mut git = GitPlugin::new();
        for (switch, shown) in [
            (Switch::On, true),
            (Switch::On, true),
            (Switch::Toggle, false),
            (Switch::Off, false),
            (Switch::Toggle, true),
        ] {
            stage.handle(|ctx| blame::toggle_blame(&mut git, &switch, ctx)).unwrap();
            assert_eq!(git.shared.blame_visible.load(Ordering::Relaxed), shown, "{switch:?}");
        }
    }
}
