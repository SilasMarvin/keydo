#[derive(Clone, Copy)]
pub enum CursorStyle {
    Block,
    Underline,
    Bar,
}

#[derive(Clone, Copy)]
pub struct CursorPos {
    pub x: u16,
    pub y: u16,
}

#[derive(Clone)]
pub struct Cursor {
    pub primary: CursorPos,
    pub extras: Vec<CursorPos>,
    pub style: CursorStyle,
    pub blink: bool,
}

impl Cursor {
    pub fn new(primary: CursorPos) -> Self {
        Self { primary, extras: Vec::new(), style: CursorStyle::Block, blink: true }
    }

    pub fn style(mut self, style: CursorStyle) -> Self {
        self.style = style;
        self
    }

    pub fn blink(mut self, blink: bool) -> Self {
        self.blink = blink;
        self
    }

    pub fn add_extra(mut self, pos: CursorPos) -> Self {
        self.extras.push(pos);
        self
    }
}
