use super::BufferId;
use crate::event::KeydoEvent;

pub struct OpenedBuffer;

impl KeydoEvent for OpenedBuffer {
    type Payload = BufferId;
}

pub struct ChangedActiveBuffer;

impl KeydoEvent for ChangedActiveBuffer {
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
