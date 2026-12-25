use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering;

use ahash::AHashMap;
use keydo_types::BufferId;
use parking_lot::RwLock;
use snafu::OptionExt;
use snafu::Snafu;

use super::BufferMap;
use super::core::Buffer;
use super::core::BufferLifetime;
use super::core::BufferSource;
use super::core::FileLoad;
use super::disk::destination;
use super::events::Retarget;
use super::events::SavedFile;
use crate::buffer::shared::SharedBuffer;
use crate::editorconfig::EditorConfigProperties;

/// What a call reads of the open buffers. Clone is an `Arc` clone, for workers and closures;
/// the store's writes are on [`CtxMut`](crate::context::CtxMut).
#[derive(Clone)]
pub struct BufferReads(pub(crate) Arc<BufferStore>);

impl BufferReads {
    pub fn get(&self, id: BufferId) -> Option<SharedBuffer> {
        self.0.get(id)
    }

    pub fn get_from_handle(&self, buffer_handle: &BufferHandle) -> SharedBuffer {
        self.0.get_from_handle(buffer_handle)
    }

    pub fn lease(&self, id: BufferId) -> Option<BufferHandle> {
        self.0.lease(id)
    }

    pub fn values(&self) -> Vec<SharedBuffer> {
        self.0.values()
    }

    pub fn under(&self, path: &Path) -> Vec<(BufferId, PathBuf)> {
        self.0.under(path)
    }

    pub fn holding_file(&self, path: &Path) -> Vec<BufferId> {
        self.0.holding_file(path)
    }

    pub fn contains(&self, id: BufferId) -> bool {
        self.0.contains(id)
    }

    pub fn generation(&self) -> u64 {
        self.0.generation()
    }
}

/// The open buffers. A buffer stays until [`BufferStore::remove`] removes it, or, built
/// [`while_held`](super::core::BufferBuilder::while_held), until its last [`BufferHandle`] drops.
pub struct BufferStore {
    buffers: RwLock<BufferMap>,
    leases: RwLock<LeaseRegistry>,
    closed: RwLock<Vec<BufferId>>,
    retargeted: RwLock<Vec<Retarget>>,
    /// Saves made on the loop, announced after the edits and moves made before them.
    saved: RwLock<Vec<SavedFile>>,
    /// Advanced whenever a buffer opens, closes or moves to another path.
    generation: AtomicU64,
}

impl BufferStore {
    pub(crate) fn new() -> Self {
        Self {
            buffers: RwLock::new(BufferMap::default()),
            leases: RwLock::new(LeaseRegistry::new()),
            closed: RwLock::new(Vec::new()),
            retargeted: RwLock::new(Vec::new()),
            saved: RwLock::new(Vec::new()),
            generation: AtomicU64::new(0),
        }
    }

    pub(crate) fn insert(self: &Arc<Self>, buffer: Buffer) -> BufferHandle {
        let id = buffer.id;
        let lifetime = buffer.lifetime();
        let mut leases = self.leases.write();
        self.buffers.write().insert(id, SharedBuffer::new(buffer));
        leases.register(id, lifetime);
        self.advance();
        BufferHandle { id, owner: Arc::clone(self) }
    }

    pub fn get(&self, id: BufferId) -> Option<SharedBuffer> {
        self.buffers.read().get(&id).cloned()
    }

    pub fn get_from_handle(&self, buffer_handle: &BufferHandle) -> SharedBuffer {
        self.buffers.read().get(&buffer_handle.id()).expect("It is impossible (theoretically) to have a BufferHandle that does not resolve to a buffer").clone()
    }

    pub fn lease(self: &Arc<Self>, id: BufferId) -> Option<BufferHandle> {
        self.leases.write().acquire(id).then(|| BufferHandle { id, owner: Arc::clone(self) })
    }

    pub fn values(&self) -> Vec<SharedBuffer> {
        self.buffers.read().values().cloned().collect()
    }

    /// Points each file buffer at its new path and returns the ones that moved.
    pub(crate) fn retarget(&self, moves: &[(BufferId, PathBuf)]) -> Vec<(Retarget, SharedBuffer)> {
        let buffers = self.buffers.read();
        let moved: Vec<_> = moves
            .iter()
            .filter_map(|(id, to)| {
                let buffer = buffers.get(id)?;
                let editorconfig = EditorConfigProperties::find(to);
                let mut guard = buffer.write();
                let BufferSource::File { path, load } = &guard.source else { return None };
                let from = path.clone();
                let load = load.clone();
                guard.set_file_source(to.clone(), load, &editorconfig);
                drop(guard);
                Some((Retarget::new(*id, from, to.clone()), buffer.clone()))
            })
            .collect();
        for (retarget, _) in &moved {
            self.record_retarget(retarget.clone());
        }
        moved
    }

    pub(crate) fn record_retarget(&self, retarget: Retarget) {
        let mut retargeted = self.retargeted.write();
        match retargeted.iter_mut().find(|queued| queued.buffer_id == retarget.buffer_id) {
            Some(queued) => queued.to = retarget.to,
            None => retargeted.push(retarget),
        }
        self.advance();
    }

    /// Every buffer whose file is `path` or inside it, with its path inside; asked while it exists.
    pub fn under(&self, path: &Path) -> Vec<(BufferId, PathBuf)> {
        let wanted = canonical(path);
        self.buffers
            .read()
            .values()
            .filter_map(|buffer| {
                let buffer = buffer.read();
                let BufferSource::File { path: held, .. } = &buffer.source else { return None };
                let inside = canonical(held).strip_prefix(&wanted).ok()?.to_path_buf();
                Some((buffer.id, inside))
            })
            .collect()
    }

    /// Every buffer holding all of the file at `path`, matched with symlinks resolved. Opening a
    /// file reuses its buffer, so there is at most one. A partial load, such as a picker's
    /// preview, holds only a slice of the file, so it does not count.
    pub fn holding_file(&self, path: &Path) -> Vec<BufferId> {
        let wanted = canonical(path);
        self.buffers
            .read()
            .values()
            .filter_map(|buffer| {
                let buffer = buffer.read();
                let BufferSource::File { path: held, load: FileLoad::Complete } = &buffer.source
                else {
                    return None;
                };
                (canonical(held) == wanted).then_some(buffer.id)
            })
            .collect()
    }

    pub fn contains(&self, id: BufferId) -> bool {
        self.buffers.read().contains_key(&id)
    }

    /// Removes the buffer, failing while any handle to it is held: a window showing it holds one.
    pub fn remove(&self, id: BufferId) -> Result<(), RemoveBufferError> {
        let _removed = {
            // Held across the removal, so no handle can be taken in between.
            let mut leases = self.leases.write();
            leases.unregister(id)?;
            self.closed.write().push(id);
            let removed = self.buffers.write().remove(&id);
            self.advance();
            removed
        };
        Ok(())
    }

    /// Takes the buffers closed since the last call.
    pub(crate) fn take_closed(&self) -> Vec<BufferId> {
        std::mem::take(&mut *self.closed.write())
    }

    /// A count that changes whenever a buffer opens, closes or moves to another path.
    pub fn generation(&self) -> u64 {
        self.generation.load(Ordering::Acquire)
    }

    fn advance(&self) {
        self.generation.fetch_add(1, Ordering::AcqRel);
    }

    pub(crate) fn record_saved(&self, saved: SavedFile) {
        self.saved.write().push(saved);
    }

    /// Takes the saves made on the loop since the last call, oldest first. Announce them after
    /// the edits and [moves](Self::take_retargeted), which a save's listeners expect to have heard.
    pub(crate) fn take_saved(&self) -> Vec<SavedFile> {
        std::mem::take(&mut *self.saved.write())
    }

    /// Takes the open buffers pointed at a new path since the last call, one move each.
    pub(crate) fn take_retargeted(&self) -> Vec<Retarget> {
        let mut retargeted = std::mem::take(&mut *self.retargeted.write());
        let buffers = self.buffers.read();
        retargeted.retain(|moved| {
            moved.from.as_ref() != Some(&moved.to) && buffers.contains_key(&moved.buffer_id)
        });
        retargeted
    }
}

/// `path` with its symlinks resolved. A file not on disk yet resolves through its directory, or
/// stands as it is when that is missing too.
pub fn canonical(path: &Path) -> PathBuf {
    destination(path).unwrap_or_else(|_| path.to_path_buf())
}

/// Why [`BufferStore::remove`] failed.
#[derive(Debug, Snafu, PartialEq, Eq)]
#[non_exhaustive]
pub enum RemoveBufferError {
    #[snafu(display("Buffer {buffer_id} is not open"))]
    #[non_exhaustive]
    NotOpen { buffer_id: BufferId },
    #[snafu(display("Buffer {buffer_id} is still held by {handles} handles"))]
    #[non_exhaustive]
    InUse { buffer_id: BufferId, handles: usize },
}

/// Every open buffer's lifetime and how many handles are held on it.
struct LeaseRegistry {
    buffers: AHashMap<BufferId, Leases>,
}

struct Leases {
    lifetime: BufferLifetime,
    handles: usize,
}

impl LeaseRegistry {
    fn new() -> Self {
        Self { buffers: AHashMap::new() }
    }

    /// Records a new buffer and the first handle on it.
    fn register(&mut self, buffer_id: BufferId, lifetime: BufferLifetime) {
        self.buffers.insert(buffer_id, Leases { lifetime, handles: 1 });
    }

    /// Counts a new handle on `buffer_id`. Returns `false` when it is not open.
    fn acquire(&mut self, buffer_id: BufferId) -> bool {
        let Some(leases) = self.buffers.get_mut(&buffer_id) else {
            return false;
        };
        leases.handles += 1;
        true
    }

    /// Releases a handle. Returns whether the buffer goes with it.
    fn release(&mut self, buffer_id: BufferId) -> bool {
        let Some(leases) = self.buffers.get_mut(&buffer_id) else {
            return false;
        };
        leases.handles -= 1;
        let unheld = leases.handles == 0 && leases.lifetime == BufferLifetime::WhileHeld;
        if unheld {
            self.buffers.remove(&buffer_id);
        }
        unheld
    }

    fn unregister(&mut self, buffer_id: BufferId) -> Result<(), RemoveBufferError> {
        let handles = self.buffers.get(&buffer_id).context(NotOpenSnafu { buffer_id })?.handles;
        if handles > 0 {
            return InUseSnafu { buffer_id, handles }.fail();
        }
        self.buffers.remove(&buffer_id);
        Ok(())
    }
}

pub struct BufferHandle {
    id: BufferId,
    owner: Arc<BufferStore>,
}

impl Clone for BufferHandle {
    fn clone(&self) -> Self {
        let open = self.owner.leases.write().acquire(self.id);
        assert!(open, "a held buffer cannot be removed");
        Self { id: self.id, owner: Arc::clone(&self.owner) }
    }
}

impl BufferHandle {
    pub fn id(&self) -> BufferId {
        self.id
    }
}

impl Drop for BufferHandle {
    fn drop(&mut self) {
        // Freed once the locks are released, so dropping a large buffer does not stall the store.
        let _removed = {
            let mut leases = self.owner.leases.write();
            if !leases.release(self.id) {
                return;
            }
            self.owner.closed.write().push(self.id);
            let removed = self.owner.buffers.write().remove(&self.id);
            self.owner.advance();
            removed
        };
    }
}

#[cfg(test)]
mod tests;
