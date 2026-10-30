use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;

use ahash::AHashMap;
use keydo_loader::config::fallback_base_dir;

use crate::buffer::BufferId;
use crate::buffer::core::BufferSource;
use crate::buffer::store::BufferStore;

#[derive(Debug)]
pub struct WorkspaceSnapshot<'a> {
    active_root: PathBuf,
    roots: &'a AHashMap<PathBuf, PathBuf>,
}

impl<'a> WorkspaceSnapshot<'a> {
    pub fn new(active_root: PathBuf, roots: &'a AHashMap<PathBuf, PathBuf>) -> Self {
        Self { active_root, roots }
    }

    pub fn active_root(&self) -> &PathBuf {
        &self.active_root
    }

    pub fn roots(&self) -> &'a AHashMap<PathBuf, PathBuf> {
        self.roots
    }
}

/// Each file's workspace root, found once, and the directory a window with no file is rooted at.
pub struct WorkspaceCache {
    cwd: PathBuf,
    roots_by_path: AHashMap<PathBuf, PathBuf>,
}

impl WorkspaceCache {
    pub fn new() -> Self {
        Self::rooted_at(std::env::current_dir().unwrap_or_else(|_| fallback_base_dir()))
    }

    /// A cache that roots a window with no file at `cwd`.
    pub fn rooted_at(cwd: PathBuf) -> Self {
        Self { cwd, roots_by_path: AHashMap::new() }
    }

    pub fn update_for_buffer_id(&mut self, buffers: &Arc<BufferStore>, buffer_id: BufferId) {
        let Some(buffer) = buffers.get(buffer_id) else { return };
        let buffer = buffer.read();
        if let BufferSource::File { path, .. } = &buffer.source {
            let _ = self.root_for_path(path);
        }
    }

    /// The workspace as seen from `active_buffer_id`; `None` roots at the cwd.
    pub fn snapshot(
        &mut self,
        active_buffer_id: Option<BufferId>,
        buffers: &Arc<BufferStore>,
    ) -> WorkspaceSnapshot<'_> {
        let active_root: PathBuf = active_buffer_id
            .and_then(|buffer_id| buffers.get(buffer_id))
            .and_then(|buffer| match &buffer.read().source {
                BufferSource::File { path, .. } => Some(self.root_for_path(path.as_path())),
                BufferSource::Memory { .. } => None,
            })
            .unwrap_or_else(|| self.cwd.clone());

        WorkspaceSnapshot::new(active_root, &self.roots_by_path)
    }

    fn root_for_path(&mut self, path: &Path) -> PathBuf {
        if let Some(root) = self.roots_by_path.get(path) {
            return root.clone();
        }
        let dir = path.parent().unwrap_or(path);
        let (root, _fallback) = keydo_loader::find_workspace_in(dir);
        self.roots_by_path.insert(path.to_owned(), root.clone());
        root
    }
}

impl Default for WorkspaceCache {
    fn default() -> Self {
        Self::new()
    }
}
