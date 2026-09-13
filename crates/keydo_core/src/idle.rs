//! A quiet moment.
//!
//! Nothing else in core drives time. This is the one thing that does, because "after the user
//! stops for a moment" is when work that would be wasteful per keystroke should happen: asking
//! a language server about where the cursor has come to rest, refreshing something derived.
//!
//! It is not a timer, a tick, or a frame: it fires once each time the editor goes quiet and
//! not again until something happens and it goes quiet afresh. A handler that is expensive is
//! still expensive — this only promises not to run it while the user is typing.

use crate::event::KeydoEvent;

pub struct EditorIdle;

impl KeydoEvent for EditorIdle {
    type Scope = crate::event::Global;
    type Payload = ();
}
