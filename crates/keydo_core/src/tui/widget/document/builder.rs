use std::sync::Arc;

use parking_lot::RwLock;

use crate::selection::Selection;
use crate::tui::widget::document::Document;

#[derive(Clone)]
pub struct DocumentBuilder {
    selection: Option<Selection>,
    buffer: Arc<RwLock<crate::buffer::core::Buffer>>,
}

impl DocumentBuilder {
    pub fn new(buffer: Arc<RwLock<crate::buffer::core::Buffer>>) -> Self {
        Self { selection: None, buffer }
    }

    pub fn selection(mut self, selection: Selection) -> Self {
        self.selection = Some(selection);
        self
    }

    pub fn build(mut self) -> Document {
        let mut document = Document::new(self.buffer);
        if let Some(selection) = self.selection.take() {
            document.selection = selection;
        }
        document
    }
}
