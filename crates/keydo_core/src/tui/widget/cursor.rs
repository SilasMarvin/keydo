use ratatui::layout::Position;
use serde::Deserialize;
use serde::Serialize;

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum CursorStyle {
    Block,
    Underline,
    Bar,
}

#[derive(Clone)]
pub struct Cursor {
    pub primary: Position,
    pub style: CursorStyle,
    pub blink: bool,
}

impl Cursor {
    pub fn new(primary: Position) -> Self {
        Self { primary, style: CursorStyle::Block, blink: false }
    }

    pub fn style(mut self, style: CursorStyle) -> Self {
        self.style = style;
        self
    }

    pub fn blink(mut self, blink: bool) -> Self {
        self.blink = blink;
        self
    }
}
