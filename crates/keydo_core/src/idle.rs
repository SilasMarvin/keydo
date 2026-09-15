use crate::event::KeydoEvent;

/// Fires once each time the editor has been quiet for a moment, and not again until something
/// happens and it goes quiet afresh.
pub struct EditorIdle;

impl KeydoEvent for EditorIdle {
    type Scope = crate::event::Global;
    type Payload = ();
}
