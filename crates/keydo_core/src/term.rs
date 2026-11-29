use crate::context::InWindow;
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
    type Scope = InWindow;
}

#[derive(Debug, Clone)]
pub enum TerminalInput {
    Key(crossterm::event::KeyEvent),
    Mouse(crossterm::event::MouseEvent),
    Paste(String),
}
