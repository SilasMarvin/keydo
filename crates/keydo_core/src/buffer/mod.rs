pub mod core;
pub mod disk;
pub mod events;
pub mod save;
pub mod shared;
pub mod store;

pub mod tags;

use ahash::AHashMap;
use keydo_types::BufferId;
use shared::SharedBuffer;

/// A map of open buffers, keyed by their unique ID.
pub(crate) type BufferMap = AHashMap<BufferId, SharedBuffer>;
