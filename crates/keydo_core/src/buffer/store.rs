use std::sync::Arc;

use ahash::AHashMap;
use ahash::AHashSet;
use parking_lot::RwLock;

use super::Buffer;
use super::BufferId;
use super::BufferMap;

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

    /// Takes the buffers closed since the last call, so an event can be fired for each.
    ///
    /// A buffer closes when its last handle drops, which is a `Drop` deep inside a window being
    /// torn down: there is no context there to dispatch from, so the ids wait here instead.
    pub fn take_closed(&self) -> Vec<BufferId> {
        std::mem::take(&mut *self.closed.write())
    }

    /// Puts ids back at the front of the queue, for a drain that found no one to tell.
    pub fn defer_closed(&self, ids: Vec<BufferId>) {
        let mut closed = self.closed.write();
        let pending = std::mem::replace(&mut *closed, ids);
        closed.extend(pending);
    }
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
    use ropey::Rope;

    use super::*;

    fn store() -> Arc<BufferStore> {
        Arc::new(BufferStore::new())
    }

    fn buffer() -> Buffer {
        Buffer::builder().from_rope("test", Rope::new()).build().expect("buffer")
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

    /// `remove` is the forcible path, and a buffer the store no longer has cannot close again.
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

    /// A drain that found no window to tell puts the ids back, and they stay ahead of whatever
    /// closed while they waited.
    #[test]
    fn deferred_closes_are_delivered_before_later_ones() {
        let store = store();
        let later = store.insert(buffer()).id();

        store.defer_closed(vec![7, 9]);

        assert_eq!(store.take_closed(), [7, 9, later]);
    }
}
