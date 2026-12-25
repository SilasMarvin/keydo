use crate::buffer::shared::SharedBuffer;
use crate::selection::Selection;
use crate::tui::widget::document::Document;
use crate::tui::widget::document::ViewAlign;

#[derive(Clone)]
pub struct DocumentBuilder {
    selection: Option<Selection>,
    center_on_selection: bool,
    cursor_between_chars: bool,
    buffer: SharedBuffer,
}

impl DocumentBuilder {
    pub fn new(buffer: SharedBuffer) -> Self {
        Self { selection: None, center_on_selection: false, cursor_between_chars: false, buffer }
    }

    pub fn with_selection(mut self, selection: Selection) -> Self {
        self.selection = Some(selection);
        self
    }

    pub fn center_on_selection(mut self) -> Self {
        self.center_on_selection = true;
        self
    }

    /// Puts the cursor at the primary range's head, not on its last character.
    pub(crate) fn cursor_between_chars(mut self, between: bool) -> Self {
        self.cursor_between_chars = between;
        self
    }

    pub fn build(mut self) -> Document {
        let mut document = Document::new(self.buffer);
        if let Some(selection) = self.selection.take() {
            document.set_selection(selection);
        }
        document.cursor_between_chars = self.cursor_between_chars;
        document.align = self.center_on_selection.then_some(ViewAlign::Center);
        document
    }
}
