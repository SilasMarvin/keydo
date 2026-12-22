use std::path::Path;
use std::path::PathBuf;

use ahash::AHashMap;
use parking_lot::Mutex;

use crate::buffer::core::Buffer;
use crate::buffer::core::BufferSource;

/// Each directory's workspace root, found on disk once.
#[derive(Default)]
pub(crate) struct WorkspaceRoots(Mutex<AHashMap<PathBuf, PathBuf>>);

impl WorkspaceRoots {
    /// The workspace root of the file `buffer` holds, or `cwd` for a buffer that holds none.
    pub(crate) fn root_of(&self, buffer: &Buffer, cwd: &Path) -> PathBuf {
        let BufferSource::File { path, .. } = &buffer.source else { return cwd.to_path_buf() };
        self.root_of_path(Some(path), cwd)
    }

    /// The workspace root of the file at `path`, or `cwd` for no file.
    pub(crate) fn root_of_path(&self, path: Option<&Path>, cwd: &Path) -> PathBuf {
        let Some(path) = path else { return cwd.to_path_buf() };
        let dir = path.parent().unwrap_or(path);
        if let Some(root) = self.0.lock().get(dir) {
            return root.clone();
        }
        let root = keydo_loader::find_workspace_in(dir).0;
        self.0.lock().insert(dir.to_path_buf(), root.clone());
        root
    }
}
