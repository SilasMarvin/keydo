use std::path::Path;
use std::path::PathBuf;

use crate::buffer::core::Buffer;
use crate::buffer::core::BufferSource;

/// The workspace root of the file `buffer` holds, or `cwd` for a buffer that holds none.
pub(crate) fn root_of(buffer: &Buffer, cwd: &Path) -> PathBuf {
    match &buffer.source {
        BufferSource::File { path, .. } => {
            let dir = path.parent().unwrap_or(path);
            keydo_loader::find_workspace_in(dir).0
        }
        BufferSource::Memory { .. } => cwd.to_path_buf(),
    }
}
