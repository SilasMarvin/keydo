use crate::event::KeydoEvent;

pub struct TerminalEvent;

impl KeydoEvent for TerminalEvent {
    type Payload = crossterm::event::Event;
}

#[derive(Debug, Clone)]
pub enum TerminalInput {
    Key(crossterm::event::KeyEvent),
    Mouse(crossterm::event::MouseEvent),
    Paste(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputResult {
    Handled,
    NotHandled,
}
