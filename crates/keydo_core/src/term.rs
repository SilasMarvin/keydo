use crate::event::KeydoEvent;

pub struct TerminalEvent;

impl KeydoEvent for TerminalEvent {
    type Payload = crossterm::event::Event;
}
