use super::BufferId;
use crate::event::KeydoEvent;
use crate::transaction::ChangeSet;

pub struct OpenedBuffer;

impl KeydoEvent for OpenedBuffer {
    type Payload = BufferId;
}

/// A buffer's last handle has dropped; the store no longer has it.
pub struct ClosedBuffer;

impl KeydoEvent for ClosedBuffer {
    type Payload = BufferId;
}

pub struct FocusedBuffer;

impl KeydoEvent for FocusedBuffer {
    type Payload = BufferId;
}

pub struct UnfocusedBuffer;

impl KeydoEvent for UnfocusedBuffer {
    type Payload = BufferId;
}

pub struct SavedBuffer;

impl KeydoEvent for SavedBuffer {
    type Payload = BufferId;
}

pub struct RefreshedBuffer;

impl KeydoEvent for RefreshedBuffer {
    type Payload = BufferId;
}

/// One applied transaction, carried by [`EditedBuffer`].
#[derive(Clone)]
pub struct BufferEdit {
    pub buffer_id: BufferId,
    /// The applied changes, in char coordinates.
    pub changes: ChangeSet,
    /// Post-edit `mutation_epoch`; a monotonic document version.
    pub version: u64,
}

/// Fired once per applied transaction, including undo/redo.
pub struct EditedBuffer;

impl KeydoEvent for EditedBuffer {
    type Payload = BufferEdit;
}
