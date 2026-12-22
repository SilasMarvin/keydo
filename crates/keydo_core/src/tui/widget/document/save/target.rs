use std::fs::Metadata;
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::path::PathBuf;

use snafu::OptionExt;
use snafu::ResultExt;

use super::AlreadyOpenSnafu;
use super::IrregularFileSnafu;
use super::ModifiedExternallySnafu;
use super::MultipleLinksSnafu;
use super::PartialFileSnafu;
use super::SaveBufferError;
use super::Snapshot;
use super::SourceChangedSnafu;
use super::WriteFileSnafu;
use crate::buffer::BufferId;
use crate::buffer::disk::destination;
use crate::buffer::events::BufferSaved;
use crate::buffer::events::Retarget;
use crate::buffer::store::BufferHandle;
use crate::buffer::store::BufferReads;
use crate::context::CtxMut;
use crate::context::Global;

/// A proposed new path for one buffer. Keep this through overwrite confirmation so the
/// approval applies only to the file the user saw.
pub struct SaveTarget {
    handle: BufferHandle,
    from: Option<PathBuf>,
    path: PathBuf,
    resolved: PathBuf,
    original: Option<Metadata>,
}

impl SaveTarget {
    /// Checks a new absolute path. Use [`super::save_buffer_sync`] for the current one.
    pub fn prepare(
        buffers: &BufferReads,
        id: BufferId,
        path: PathBuf,
    ) -> Result<Self, SaveBufferError> {
        let handle = buffers.lease(id).context(SourceChangedSnafu)?;
        let buffer = buffers.get_from_handle(&handle);
        let from = {
            let buffer = buffer.read();
            if buffer.source.path().is_some() && !buffer.holds_whole_file() {
                return PartialFileSnafu.fail();
            }
            buffer.source.path().map(Path::to_owned)
        };
        let resolved = resolve(&path)?;
        let original = super::inspect(&resolved)?;
        if let Some(meta) = &original {
            if meta.nlink() > 1 {
                return MultipleLinksSnafu { path }.fail();
            }
            // Avoid asking to overwrite a file that is already open.
            check_available(buffers, &resolved)?;
        }
        Ok(Self { handle, from, path, resolved, original })
    }

    pub fn needs_confirmation(&self) -> bool {
        self.original.is_some()
    }

    /// Save synchronously after any [required confirmation](Self::needs_confirmation).
    /// Changes the buffer's path and dispatches [`BufferSaved`] only after the write succeeds.
    pub fn save(self, ctx: &mut CtxMut<'_, Global>) -> Result<(), SaveBufferError> {
        let Self { handle, from, path, resolved, original } = self;
        // Another pane may have opened the destination while the prompt was waiting.
        check_available(ctx.buffers(), &resolved)?;
        let buffer = ctx.buffers().get_from_handle(&handle);
        let saving = buffer.read().saving();
        let mut newest = saving.lock();
        let snapshot = {
            let mut guard = buffer.write();
            if guard.source.path() != from.as_deref() {
                return SourceChangedSnafu.fail();
            }
            Snapshot::take(&mut guard)
        };
        let file = super::stage(
            &resolved,
            original.as_ref(),
            &snapshot.text,
            snapshot.encoding,
            snapshot.has_bom,
        )?;
        if resolve(&path)? != resolved {
            return ModifiedExternallySnafu { path }.fail();
        }
        let stamp = super::publish(&resolved, original, file)?;
        let mut guard = buffer.write();
        guard.adopt_file(path.clone(), ctx.runtime().languages());
        snapshot.mark_saved(&mut guard, &mut newest, stamp);
        drop(guard);
        drop(newest);
        ctx.buffers().0.record_retarget(Retarget::new(handle.id(), from, path));
        ctx.dispatch().dispatch_event::<BufferSaved>(handle.id());
        Ok(())
    }
}

fn resolve(path: &Path) -> Result<PathBuf, SaveBufferError> {
    if !path.is_absolute() {
        return IrregularFileSnafu { path }.fail();
    }
    destination(path).context(WriteFileSnafu { path })
}

fn check_available(buffers: &BufferReads, path: &Path) -> Result<(), SaveBufferError> {
    if !buffers.holding_file(path).is_empty() {
        return AlreadyOpenSnafu { path }.fail();
    }
    Ok(())
}
