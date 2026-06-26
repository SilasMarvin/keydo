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
}

impl BufferStore {
    pub fn new() -> Self {
        Self {
            buffers: RwLock::new(BufferMap::default()),
            leases: RwLock::new(LeaseRegistry::new()),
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
        self.buffers.write().remove(&id);
        self.leases.write().remove_all(id);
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
        if should_remove {
            self.owner.buffers.write().remove(&self.id);
        }
    }
}
