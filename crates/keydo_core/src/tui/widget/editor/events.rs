use crate::buffer::BufferId;
use crate::event::KeydoEvent;
use crate::selection::Selection;
use crate::window::WindowId;

/// Where an editor's selection now is, carried by [`SelectionChanged`].
#[derive(Clone, Debug, PartialEq)]
pub struct SelectionChange {
    pub window: WindowId,
    pub buffer_id: BufferId,
    pub selection: Selection,
    /// The buffer's `mutation_epoch` the selection is measured against.
    pub version: u64,
}

/// An editor's selection moved since it last settled, or the editor is settling for the first time.
pub struct SelectionChanged;

impl KeydoEvent for SelectionChanged {
    type Payload = SelectionChange;

    fn addressed_to(change: &SelectionChange) -> Option<WindowId> {
        Some(change.window)
    }
}
