use crate::event::KeydoEvent;
use crate::window::WindowId;

/// Input from a terminal, delivered only to the window it happened in.
pub struct TerminalEvent;

#[derive(Debug, Clone)]
pub struct TerminalInputEvent {
    pub window_id: WindowId,
    pub input: crossterm::event::Event,
}

impl KeydoEvent for TerminalEvent {
    type Payload = TerminalInputEvent;

    fn addressed_to(payload: &Self::Payload) -> Option<WindowId> {
        Some(payload.window_id)
    }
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
