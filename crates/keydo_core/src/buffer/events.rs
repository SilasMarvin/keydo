use std::path::PathBuf;

use keydo_types::BufferId;
use keydo_types::WindowId;

use super::core::Buffer;
use crate::context::Global;
use crate::context::InWindow;
use crate::event::Event;
use crate::mode::ModeId;
use crate::transaction::ChangeSet;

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
    /// The previous path, or `None` when a memory buffer first became a file.
    pub from: Option<PathBuf>,
    /// As the move named it.
    pub to: PathBuf,
}

impl Retarget {
    pub fn new(buffer_id: BufferId, from: impl Into<Option<PathBuf>>, to: PathBuf) -> Self {
        Self { buffer_id, from: from.into(), to }
    }
}

/// A buffer acquired a path or changed paths, including through a filesystem rename.
pub struct BufferRetargeted;

impl Event for BufferRetargeted {
    type Payload = Retarget;
    type Scope = Global;
}

/// A window's main editor now shows this buffer; delivered in that window.
pub struct BufferFocused;

impl Event for BufferFocused {
    type Payload = BufferId;
    type Scope = InWindow;
}

/// A window's main editor no longer shows this buffer; delivered in that window.
pub struct BufferUnfocused;

impl Event for BufferUnfocused {
    type Payload = BufferId;
    type Scope = InWindow;
}

/// The file written by a save, even if the buffer has since changed paths.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct SavedFile {
    pub buffer_id: BufferId,
    pub path: PathBuf,
    source_generation: u64,
}

impl SavedFile {
    pub fn of(buffer: &Buffer) -> Option<Self> {
        Some(Self {
            buffer_id: buffer.id(),
            path: buffer.source().path()?.to_owned(),
            source_generation: buffer.source_generation(),
        })
    }

    /// Whether the buffer still refers to the same file. Its text may have changed.
    pub fn is_current(&self, buffer: &Buffer) -> bool {
        self.buffer_id == buffer.id() && self.source_generation == buffer.source_generation()
    }
}

/// A successful write. A worker's notification may arrive after a subsequent Save As.
pub struct BufferSaved;

impl Event for BufferSaved {
    type Payload = SavedFile;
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
    pub fn new(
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
