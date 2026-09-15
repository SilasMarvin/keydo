//! The editor going quiet: [`EditorIdle`] fires once each time nothing has happened for a
//! moment, and not again until something does and the editor goes quiet afresh.

use crate::event::KeydoEvent;

pub struct EditorIdle;

impl KeydoEvent for EditorIdle {
    type Scope = crate::event::Global;
    type Payload = ();
}
