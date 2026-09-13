use super::BufferId;
use crate::event::KeydoEvent;
use crate::transaction::ChangeSet;

pub struct OpenedBuffer;

impl KeydoEvent for OpenedBuffer {
    type Scope = crate::event::Global;
    type Payload = BufferId;
}

/// Fired once per buffer the editor has dropped, after the fact: a buffer closes when the last
/// handle to it goes away, so there is nothing left to read by the time this arrives — only the
/// id, to forget it by.
pub struct ClosedBuffer;

impl KeydoEvent for ClosedBuffer {
    type Scope = crate::event::Global;
    type Payload = BufferId;
}

/// A buffer became the one being edited.
///
/// Carries only the buffer, because that is all any listener has wanted: which window did the
/// focusing is not in the payload and so is not knowable here. If that is ever needed, it
/// belongs in the payload rather than in how the event is delivered.
pub struct FocusedBuffer;

impl KeydoEvent for FocusedBuffer {
    type Scope = crate::event::Global;
    type Payload = BufferId;
}

pub struct UnfocusedBuffer;

impl KeydoEvent for UnfocusedBuffer {
    type Scope = crate::event::Global;
    type Payload = BufferId;
}

pub struct SavedBuffer;

impl KeydoEvent for SavedBuffer {
    type Scope = crate::event::Global;
    type Payload = BufferId;
}

pub struct RefreshedBuffer;

impl KeydoEvent for RefreshedBuffer {
    type Scope = crate::event::Global;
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
    type Scope = crate::event::Global;
    type Payload = BufferEdit;
}
