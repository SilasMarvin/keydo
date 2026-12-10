use std::path::PathBuf;

use super::BufferId;
use crate::context::Global;
use crate::event::Event;
use crate::mode::ModeId;
use crate::transaction::ChangeSet;
use crate::window::WindowId;

pub struct BufferOpened;

impl Event for BufferOpened {
    type Payload = BufferId;
    type Scope = Global;
}

/// A buffer left the store: removed, or a while-held buffer's last handle dropped.
pub struct BufferClosed;

impl Event for BufferClosed {
    type Payload = BufferId;
    type Scope = Global;
}

/// A buffer pointed at a new path, carried by [`BufferRetargeted`].
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Retarget {
    pub buffer_id: BufferId,
    /// As the buffer held it.
    pub from: PathBuf,
    /// As the move named it.
    pub to: PathBuf,
}

impl Retarget {
    #[cfg(any(feature = "runner", feature = "test-support", test))]
    #[doc(hidden)]
    pub fn new(buffer_id: BufferId, from: PathBuf, to: PathBuf) -> Self {
        Self { buffer_id, from, to }
    }
}

/// A buffer now holds a different path: its file, or a directory above it, was renamed.
pub struct BufferRetargeted;

impl Event for BufferRetargeted {
    type Payload = Retarget;
    type Scope = Global;
}

pub struct BufferFocused;

impl Event for BufferFocused {
    type Payload = BufferId;
    type Scope = Global;
}

pub struct BufferUnfocused;

impl Event for BufferUnfocused {
    type Payload = BufferId;
    type Scope = Global;
}

pub struct BufferSaved;

impl Event for BufferSaved {
    type Payload = BufferId;
    type Scope = Global;
}

pub struct BufferRefreshed;

impl Event for BufferRefreshed {
    type Payload = BufferId;
    type Scope = Global;
}

/// A buffer gained or lost unsaved changes, carried by [`BufferModifiedChanged`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct ModifiedChange {
    pub buffer_id: BufferId,
    pub modified: bool,
}

impl ModifiedChange {
    #[cfg(any(feature = "runner", feature = "test-support", test))]
    #[doc(hidden)]
    pub fn new(buffer_id: BufferId, modified: bool) -> Self {
        Self { buffer_id, modified }
    }
}

/// Fired when an edit, undo, save or reload changes whether a buffer is modified.
pub struct BufferModifiedChanged;

impl Event for BufferModifiedChanged {
    type Payload = ModifiedChange;
    type Scope = Global;
}

/// One applied transaction, carried by [`BufferEdited`].
#[derive(Clone)]
#[non_exhaustive]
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

impl BufferEdit {
    /// An edit as the editor in `window` would announce it, typed in `typed_in`.
    #[cfg(any(test, feature = "test-support"))]
    pub fn for_test(
        buffer_id: BufferId,
        changes: ChangeSet,
        version: u64,
        window: Option<WindowId>,
        typed_in: Option<ModeId>,
    ) -> Self {
        Self { buffer_id, changes, version, window, typed_in }
    }
}

/// Fired once per applied transaction, including undo/redo.
pub struct BufferEdited;

impl Event for BufferEdited {
    type Payload = BufferEdit;
    type Scope = Global;
}
