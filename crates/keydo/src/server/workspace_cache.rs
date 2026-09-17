use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;

use ahash::AHashMap;
use keydo_core::buffer::BufferId;
use keydo_core::buffer::store::BufferStore;
use keydo_core::workspace::WorkspaceSnapshot;
use keydo_loader::config::fallback_base_dir;

pub struct WorkspaceCache {
    cwd: PathBuf,
    roots_by_path: AHashMap<PathBuf, PathBuf>,
}

impl WorkspaceCache {
    pub fn new() -> Self {
        let cwd = std::env::current_dir().unwrap_or_else(|_| fallback_base_dir());
        Self { cwd, roots_by_path: AHashMap::new() }
    }

    pub fn update_for_buffer_id(&mut self, buffers: &Arc<BufferStore>, buffer_id: BufferId) {
        let Some(buffer) = buffers.get(buffer_id) else { return };
        let buffer = buffer.read();
        if let keydo_core::buffer::core::BufferSource::File { path, .. } = &buffer.source {
            let _ = self.root_for_path(path);
        }
    }

    /// The workspace as seen from `active_buffer_id`: its root is the one containing that
    /// buffer's file. `None` -- no active buffer, or one with no file -- roots at the cwd.
    pub fn snapshot(
        &mut self,
        active_buffer_id: Option<BufferId>,
        buffers: &Arc<BufferStore>,
    ) -> WorkspaceSnapshot<'_> {
        let active_root: PathBuf = active_buffer_id
            .and_then(|buffer_id| buffers.get(buffer_id))
            .and_then(|buffer| {
                let source = &buffer.read().source;
                match source {
                    keydo_core::buffer::core::BufferSource::File { path, .. } => {
                        Some(self.root_for_path(path.as_path()))
                    }
                    keydo_core::buffer::core::BufferSource::Memory { .. } => None,
                }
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
