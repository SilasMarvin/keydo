use std::fs::Metadata;
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;

use parking_lot::Mutex;
use snafu::OptionExt;
use snafu::ResultExt;
use tempfile::NamedTempFile;
use tokio::sync::OwnedMutexGuard;

use super::AlreadyOpenSnafu;
use super::BusySnafu;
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
use crate::event::Event;
use crate::history::RevisionId;

/// A proposed new path for one buffer. Keep this through overwrite confirmation so the
/// approval applies only to the file the user saw.
pub struct SaveTarget {
    handle: BufferHandle,
    from: Option<PathBuf>,
    path: Arc<PathBuf>,
    resolved: PathBuf,
    original: Option<Metadata>,
}

impl SaveTarget {
    /// Checks a new path. Use [`super::save_buffer`] for the current one.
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
        check_available(buffers, &resolved)?;
        let original = super::inspect(&resolved)?;
        if original.as_ref().is_some_and(|meta| meta.nlink() > 1) {
            return MultipleLinksSnafu { path }.fail();
        }
        Ok(Self { handle, from, path: Arc::new(path), resolved, original })
    }

    pub fn needs_confirmation(&self) -> bool {
        self.original.is_some()
    }

    /// Snapshots now and sends `E` after the temporary file is synced. Ask before submitting a
    /// target that [needs confirmation](Self::needs_confirmation). The handler for `E` must
    /// call [`StagedSave::commit`]. Dropping the event discards the temporary file.
    pub fn submit<E: Event<Scope = Global, Payload = StagedSave>>(
        self,
        ctx: &mut CtxMut<'_, Global>,
    ) -> Result<(), SaveBufferError> {
        let buffer = ctx.buffers().get_from_handle(&self.handle);
        let (newest, snapshot) = {
            let mut buffer = buffer.write();
            if buffer.source.path() != self.from.as_deref() {
                return SourceChangedSnafu.fail();
            }
            // Reserve before spawning so a later save cannot race ahead to the old path.
            let newest = buffer.saving().try_lock_owned().ok().context(BusySnafu)?;
            buffer.saving_as = Arc::downgrade(&self.path);
            (newest, Snapshot::take(&mut buffer))
        };
        let dispatch = ctx.dispatch().clone();
        tokio::task::spawn_blocking(move || {
            let Snapshot { ticket, revision, text, encoding, has_bom } = snapshot;
            match super::stage(&self.resolved, self.original.as_ref(), &text, encoding, has_bom) {
                Ok(file) => {
                    let write = Pending { target: self, file, newest, ticket, revision };
                    dispatch.dispatch_event::<E>(StagedSave(Mutex::new(Some(write))));
                }
                Err(err) => super::failed(&dispatch, err),
            }
        });
        Ok(())
    }
}

/// A synced snapshot. Only the editor loop can check the open buffers and publish it
/// without another open slipping between those operations.
pub struct StagedSave(Mutex<Option<Pending>>);

impl StagedSave {
    /// Publish at most once. Announces [`BufferSaved`] on success or a user notification on
    /// failure.
    pub fn commit(&self, ctx: &mut CtxMut<'_, Global>) {
        if let Some(write) = self.0.lock().take()
            && let Err(err) = write.commit(ctx)
        {
            super::failed(ctx.dispatch(), err);
        }
    }
}

struct Pending {
    target: SaveTarget,
    file: NamedTempFile,
    newest: OwnedMutexGuard<u64>,
    ticket: u64,
    revision: RevisionId,
}

impl Pending {
    fn commit(self, ctx: &mut CtxMut<'_, Global>) -> Result<(), SaveBufferError> {
        let Self { target, file, mut newest, ticket, revision } = self;
        let SaveTarget { handle, from, path, resolved, original } = target;
        if resolve(&path)? != resolved {
            return ModifiedExternallySnafu { path: path.as_path() }.fail();
        }
        check_available(ctx.buffers(), &resolved)?;
        let buffer = ctx.buffers().get_from_handle(&handle);
        let mut guard = buffer.write();
        if guard.source.path() != from.as_deref() {
            return SourceChangedSnafu.fail();
        }
        let stamp = super::publish(&resolved, original, file)?;
        *newest = ticket;
        let path = Arc::unwrap_or_clone(path);
        guard.adopt_file(path.clone(), ctx.runtime().languages());
        super::saved(&mut guard, stamp, revision);
        drop(guard);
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
