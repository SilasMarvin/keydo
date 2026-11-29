use std::path::PathBuf;

use super::BufferId;
use crate::context::Global;
use crate::event::KeydoEvent;
use crate::mode::ModeId;
use crate::transaction::ChangeSet;
use crate::window::WindowId;

pub struct OpenedBuffer;

impl KeydoEvent for OpenedBuffer {
    type Payload = BufferId;
    type Scope = Global;
}

/// A buffer left the store: removed, or a while-held buffer's last handle dropped.
pub struct ClosedBuffer;

impl KeydoEvent for ClosedBuffer {
    type Payload = BufferId;
    type Scope = Global;
}

/// A buffer pointed at a new path, carried by [`RetargetedBuffer`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Retarget {
    pub buffer_id: BufferId,
    /// As the buffer held it.
    pub from: PathBuf,
    /// As the move named it.
    pub to: PathBuf,
}

/// A buffer now holds a different path: its file, or a directory above it, was renamed.
pub struct RetargetedBuffer;

impl KeydoEvent for RetargetedBuffer {
    type Payload = Retarget;
    type Scope = Global;
}

pub struct FocusedBuffer;

impl KeydoEvent for FocusedBuffer {
    type Payload = BufferId;
    type Scope = Global;
}

pub struct UnfocusedBuffer;

impl KeydoEvent for UnfocusedBuffer {
    type Payload = BufferId;
    type Scope = Global;
}

pub struct SavedBuffer;

impl KeydoEvent for SavedBuffer {
    type Payload = BufferId;
    type Scope = Global;
}

pub struct RefreshedBuffer;

impl KeydoEvent for RefreshedBuffer {
    type Payload = BufferId;
    type Scope = Global;
}

/// A buffer gained or lost unsaved changes, carried by [`ModifiedChanged`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ModifiedChange {
    pub buffer_id: BufferId,
    pub modified: bool,
}

/// Fired when an edit, undo, save or reload changes whether a buffer is modified.
pub struct ModifiedChanged;

impl KeydoEvent for ModifiedChanged {
    type Payload = ModifiedChange;
    type Scope = Global;
}

/// One applied transaction, carried by [`EditedBuffer`].
#[derive(Clone)]
pub struct BufferEdit {
    pub buffer_id: BufferId,
    /// The applied changes, in char coordinates.
    pub changes: ChangeSet,
    /// Post-edit `mutation_epoch`; a monotonic document version.
    pub version: u64,
    /// The window of the editor that applied this edit, whose cursor it moved; `None` when no
    /// window made it.
    pub window: Option<WindowId>,
    /// For text the user typed, the mode it was typed in; `None` for a paste, a deletion, an
    /// undo or an action's edit. `Some` only when `window` is.
    pub typed_in: Option<ModeId>,
}

/// Fired once per applied transaction, including undo/redo.
pub struct EditedBuffer;

impl KeydoEvent for EditedBuffer {
    type Payload = BufferEdit;
    type Scope = Global;
}
