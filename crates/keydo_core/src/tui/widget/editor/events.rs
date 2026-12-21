use crate::buffer::BufferId;
use crate::context::InWindow;
use crate::event::Event;
use crate::selection::Selection;
use crate::window::WindowId;

/// Where an editor's selection now is, carried by [`SelectionChanged`].
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct SelectionChange {
    pub window: WindowId,
    pub buffer_id: BufferId,
    pub selection: Selection,
    /// The buffer's `mutation_epoch` the selection is measured against.
    pub version: u64,
}

impl SelectionChange {
    pub fn new(window: WindowId, buffer_id: BufferId, selection: Selection, version: u64) -> Self {
        Self { window, buffer_id, selection, version }
    }
}

/// An editor's selection moved since it last settled, or the editor is settling for the first time.
pub struct SelectionChanged;

impl Event for SelectionChanged {
    type Payload = SelectionChange;
    type Scope = InWindow;
}
