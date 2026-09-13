use crate::event::KeydoEvent;

pub struct TerminalEvent;

impl crate::event::WindowEvent for TerminalEvent {}

impl KeydoEvent for TerminalEvent {
    type Payload = crossterm::event::Event;
}

#[derive(Debug, Clone)]
pub enum TerminalInput {
    Key(crossterm::event::KeyEvent),
    Mouse(crossterm::event::MouseEvent),
    Paste(String),
}

// Currently this is a yes / no but in the future we may extend it
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputResult {
    Handled,
    NotHandled,
}
