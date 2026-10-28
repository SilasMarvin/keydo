use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;

use ahash::AHashMap;
use ahash::AHashSet;
use parking_lot::RwLock;

use super::Buffer;
use super::BufferId;
use super::BufferMap;
use super::core::BufferSource;
use super::core::FileLoad;

pub struct BufferStore {
    buffers: RwLock<BufferMap>,
    leases: RwLock<LeaseRegistry>,
    closed: RwLock<Vec<BufferId>>,
}

impl BufferStore {
    pub fn new() -> Self {
        Self {
            buffers: RwLock::new(BufferMap::default()),
            leases: RwLock::new(LeaseRegistry::new()),
            closed: RwLock::new(Vec::new()),
        }
    }

    pub fn insert(self: &Arc<Self>, buffer: Buffer) -> BufferHandle {
        let id = buffer.id;
        self.buffers.write().insert(id, Arc::new(RwLock::new(buffer)));
        let lease_id = self.leases.write().acquire(id);
        BufferHandle { id, lease_id, owner: Arc::clone(self) }
    }

    pub fn get(&self, id: BufferId) -> Option<Arc<RwLock<Buffer>>> {
        self.buffers.read().get(&id).cloned()
    }

    pub fn get_from_handle(&self, buffer_handle: &BufferHandle) -> Arc<RwLock<Buffer>> {
        Arc::clone(self.buffers.read().get(&buffer_handle.id()).expect("It is impossible (theoretically) to have a BufferHandle that does not resolve to a buffer"))
    }

    pub fn lease(self: &Arc<Self>, id: BufferId) -> Option<BufferHandle> {
        if !self.contains(id) {
            return None;
        }
        let lease_id = self.leases.write().acquire(id);
        Some(BufferHandle { id, lease_id, owner: Arc::clone(self) })
    }

    pub fn values(&self) -> Vec<Arc<RwLock<Buffer>>> {
        self.buffers.read().values().cloned().collect()
    }

    /// Points each of `ids` at `to`, skipping those with no file, and returns the ones that moved.
    pub fn retarget(
        &self,
        ids: &[BufferId],
        to: &std::path::Path,
    ) -> Vec<(BufferId, Arc<RwLock<Buffer>>)> {
        let buffers = self.buffers.read();
        ids.iter()
            .filter_map(|id| {
                let buffer = buffers.get(id)?;
                let mut guard = buffer.write();
                let BufferSource::File { load, .. } = &guard.source else { return None };
                guard.source = BufferSource::File { path: to.to_path_buf(), load: load.clone() };
                drop(guard);
                Some((*id, Arc::clone(buffer)))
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

    pub fn remove(&self, id: BufferId) {
        let existed = self.buffers.write().remove(&id).is_some();
        self.leases.write().remove_all(id);
        if existed {
            self.closed.write().push(id);
        }
    }

    /// Takes the buffers closed since the last call.
    pub fn take_closed(&self) -> Vec<BufferId> {
        std::mem::take(&mut *self.closed.write())
    }
}

/// `path` with its symlinks resolved, or as it stands when it names nothing on disk.
pub fn canonical(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| path.to_path_buf())
}

impl Default for BufferStore {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct LeaseId(u64);

struct LeaseRegistry {
    leases: AHashMap<BufferId, AHashSet<LeaseId>>,
}

impl LeaseRegistry {
    fn new() -> Self {
        Self { leases: AHashMap::new() }
    }

    fn acquire(&mut self, buffer_id: BufferId) -> LeaseId {
        let lease_id = LeaseId(rand::random());
        self.leases.entry(buffer_id).or_default().insert(lease_id);
        lease_id
    }

    fn release(&mut self, buffer_id: BufferId, lease_id: LeaseId) -> bool {
        let Some(set) = self.leases.get_mut(&buffer_id) else {
            return false;
        };
        set.remove(&lease_id);
        if set.is_empty() {
            self.leases.remove(&buffer_id);
            return true;
        }
        false
    }

    fn remove_all(&mut self, buffer_id: BufferId) {
        self.leases.remove(&buffer_id);
    }
}

pub struct BufferHandle {
    id: BufferId,
    lease_id: LeaseId,
    owner: Arc<BufferStore>,
}

impl Clone for BufferHandle {
    fn clone(&self) -> Self {
        let lease_id = self.owner.leases.write().acquire(self.id);
        Self { id: self.id, lease_id, owner: Arc::clone(&self.owner) }
    }
}

impl BufferHandle {
    pub fn id(&self) -> BufferId {
        self.id
    }
}

impl Drop for BufferHandle {
    fn drop(&mut self) {
        let should_remove = {
            let mut leases = self.owner.leases.write();
            leases.release(self.id, self.lease_id)
        };
        if should_remove && self.owner.buffers.write().remove(&self.id).is_some() {
            self.owner.closed.write().push(self.id);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::path::PathBuf;

    use ropey::Rope;

    use super::*;
    use crate::buffer::core::FileLoad;

    fn store() -> Arc<BufferStore> {
        Arc::new(BufferStore::new())
    }

    fn buffer() -> Buffer {
        Buffer::builder().from_rope("test", Rope::new()).build().expect("buffer")
    }

    fn file(path: &str) -> Buffer {
        Buffer::from_rope_with_source(
            BufferSource::File { path: PathBuf::from(path), load: FileLoad::Complete },
            Rope::new(),
            None,
        )
    }

    fn path_of(store: &BufferStore, id: BufferId) -> PathBuf {
        let buffer = store.get(id).expect("still open");
        let buffer = buffer.read();
        match &buffer.source {
            BufferSource::File { path, .. } => path.clone(),
            BufferSource::Memory { .. } => panic!("a file buffer"),
        }
    }

    fn partial(path: &str) -> Buffer {
        Buffer::from_rope_with_source(
            BufferSource::File {
                path: PathBuf::from(path),
                load: FileLoad::Partial { line_range: 0..10, truncated: false },
            },
            Rope::new(),
            None,
        )
    }

    /// A fresh directory under the system temp dir.
    fn scratch(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("keydo-store-{name}-{}", rand::random::<u64>()));
        std::fs::create_dir_all(&dir).expect("scratch dir");
        dir
    }

    #[test]
    fn a_file_is_found_by_the_buffer_holding_it() {
        let store = store();
        let held = store.insert(file("/work/foo.rs"));
        let _other = store.insert(file("/work/other.rs"));

        assert_eq!(store.holding_file(Path::new("/work/foo.rs")), [held.id()]);
        assert!(store.holding_file(Path::new("/work/missing.rs")).is_empty());
    }

    #[test]
    fn a_partial_load_and_a_scratch_buffer_do_not_hold_a_file() {
        let store = store();
        let _partial = store.insert(partial("/work/foo.rs"));
        let _scratch = store.insert(buffer());

        assert!(store.holding_file(Path::new("/work/foo.rs")).is_empty());
    }

    #[test]
    fn a_file_reached_through_a_link_or_a_dot_is_the_same_file() {
        let dir = scratch("same-file");
        let real = dir.join("foo.rs");
        std::fs::write(&real, "fn main() {}\n").expect("write");
        let link = dir.join("link.rs");
        std::os::unix::fs::symlink(&real, &link).expect("symlink");
        let store = store();
        let held = store.insert(file(real.to_str().expect("utf-8")));

        assert_eq!(store.holding_file(&link), [held.id()], "through a symlink");
        assert_eq!(store.holding_file(&dir.join(".").join("foo.rs")), [held.id()], "through a dot");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_closed_buffer_no_longer_holds_its_file() {
        let store = store();
        let held = store.insert(file("/work/foo.rs"));

        drop(held);

        assert!(store.holding_file(Path::new("/work/foo.rs")).is_empty());
    }

    #[test]
    fn a_moved_file_takes_the_named_buffers_along_and_leaves_the_rest() {
        let store = store();
        let one = store.insert(file("/work/foo.rs"));
        let two = store.insert(file("/work/foo.rs"));
        let elsewhere = store.insert(file("/work/other.rs"));

        let moved = store.retarget(&[one.id(), two.id()], Path::new("/work/bar.rs"));

        assert_eq!(moved.iter().map(|(id, _)| *id).collect::<Vec<_>>(), [one.id(), two.id()]);
        assert_eq!(path_of(&store, one.id()), Path::new("/work/bar.rs"));
        assert_eq!(path_of(&store, two.id()), Path::new("/work/bar.rs"));
        assert_eq!(path_of(&store, elsewhere.id()), Path::new("/work/other.rs"));
    }

    #[test]
    fn a_moved_buffer_comes_back_readable() {
        let store = store();
        let handle = store.insert(file("/work/foo.rs"));

        let moved = store.retarget(&[handle.id()], Path::new("/work/bar.rs"));

        let (_, buffer) = moved.first().expect("it moved");
        assert!(!buffer.is_locked(), "handed back unlocked");
    }

    #[test]
    fn a_scratch_buffer_and_a_closed_one_have_no_file_to_move() {
        let store = store();
        let scratch = store.insert(buffer());
        let gone = store.insert(file("/work/foo.rs")).id();
        store.remove(gone);

        assert!(store.retarget(&[scratch.id(), gone], Path::new("/work/bar.rs")).is_empty());
    }

    #[test]
    fn a_buffer_closes_when_its_last_handle_drops() {
        let store = store();
        let handle = store.insert(buffer());
        let id = handle.id();
        let second = handle.clone();

        drop(handle);
        assert!(store.take_closed().is_empty(), "one of two holders let go");

        drop(second);
        assert_eq!(store.take_closed(), [id]);
    }

    #[test]
    fn draining_twice_reports_a_close_once() {
        let store = store();
        let id = store.insert(buffer()).id();

        assert_eq!(store.take_closed(), [id]);
        assert!(store.take_closed().is_empty());
    }

    #[test]
    fn removing_a_buffer_closes_it_exactly_once() {
        let store = store();
        let handle = store.insert(buffer());
        let id = handle.id();

        store.remove(id);
        store.remove(id);

        assert_eq!(store.take_closed(), [id]);
        drop(handle);
        assert!(store.take_closed().is_empty());
    }
}
