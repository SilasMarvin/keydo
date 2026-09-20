use std::sync::Arc;

use parking_lot::RwLock;

use crate::selection::Selection;
use crate::tui::widget::document::Document;
use crate::tui::widget::document::ViewAlign;
use crate::tui::widget::document::layout::GlobalLayoutRegistry;

#[derive(Clone)]
pub struct DocumentBuilder {
    selection: Option<Selection>,
    center_on_selection: bool,
    buffer: Arc<RwLock<crate::buffer::core::Buffer>>,
    layouts: Arc<GlobalLayoutRegistry>,
}

impl DocumentBuilder {
    pub fn new(
        buffer: Arc<RwLock<crate::buffer::core::Buffer>>,
        layouts: Arc<GlobalLayoutRegistry>,
    ) -> Self {
        Self { selection: None, center_on_selection: false, buffer, layouts }
    }

    pub fn selection(mut self, selection: Selection) -> Self {
        self.selection = Some(selection);
        self
    }

    pub fn center_on_selection(mut self) -> Self {
        self.center_on_selection = true;
        self
    }

    pub fn build(mut self) -> Document {
        let mut document = Document::new(self.buffer, self.layouts);
        if let Some(selection) = self.selection.take() {
            document.set_selection(selection);
        }
        document.state.align_on_next_render = self.center_on_selection.then_some(ViewAlign::Center);
        document
    }
}
