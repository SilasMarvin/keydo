use std::ops::Deref;
use std::ops::DerefMut;
use std::sync::Arc;

use parking_lot::RwLock;
use parking_lot::RwLockReadGuard;
use parking_lot::RwLockWriteGuard;

use crate::buffer::core::Buffer;

/// A buffer shared between the windows, widgets and tasks that hold it. Clones share one buffer.
#[derive(Clone)]
pub struct SharedBuffer(Arc<RwLock<Buffer>>);

impl SharedBuffer {
    pub fn new(buffer: Buffer) -> Self {
        Self(Arc::new(RwLock::new(buffer)))
    }

    /// Reads the buffer, waiting for a writer to finish.
    pub fn read(&self) -> BufferRef<'_> {
        BufferRef(self.0.read())
    }

    /// Reads the buffer even while a writer waits, for a reader that may already hold it.
    pub fn read_recursive(&self) -> BufferRef<'_> {
        BufferRef(self.0.read_recursive())
    }

    /// Writes the buffer, waiting for every reader and writer to finish.
    pub fn write(&self) -> BufferMut<'_> {
        BufferMut(self.0.write())
    }

    #[cfg(test)]
    pub(crate) fn is_locked(&self) -> bool {
        self.0.is_locked()
    }

    /// Whether `self` and `other` are the same buffer.
    pub fn ptr_eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl std::fmt::Debug for SharedBuffer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.0.try_read() {
            Some(buffer) => f.debug_tuple("SharedBuffer").field(&buffer.id).finish(),
            None => f.write_str("SharedBuffer(<locked>)"),
        }
    }
}

/// A read lock on a [`SharedBuffer`].
pub struct BufferRef<'a>(RwLockReadGuard<'a, Buffer>);

impl Deref for BufferRef<'_> {
    type Target = Buffer;

    fn deref(&self) -> &Buffer {
        &self.0
    }
}

/// A write lock on a [`SharedBuffer`].
pub struct BufferMut<'a>(RwLockWriteGuard<'a, Buffer>);

impl Deref for BufferMut<'_> {
    type Target = Buffer;

    fn deref(&self) -> &Buffer {
        &self.0
    }
}

impl DerefMut for BufferMut<'_> {
    fn deref_mut(&mut self) -> &mut Buffer {
        &mut self.0
    }
}
