pub mod core;
pub mod disk;
pub mod events;
pub mod store;

pub mod tags;

use core::Buffer;
use std::sync::Arc;

use ahash::AHashMap;
use parking_lot::RwLock;

pub type BufferId = u64;

/// A map of open buffers, keyed by their unique ID.
pub type BufferMap = AHashMap<BufferId, Arc<RwLock<Buffer>>>;
