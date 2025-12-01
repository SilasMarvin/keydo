use std::sync::Arc;

use ratatui::layout::Rect;
use tokio::sync::RwLock;

use crate::tui::widget::KeydoWidget;
use crate::tui::widget::WidgetContext;

pub struct Editor {
    buffer: Arc<RwLock<crate::buffer::Buffer>>,
}

impl Editor {
    pub fn new(buffer: Arc<RwLock<crate::buffer::Buffer>>) -> Self {
        Self { buffer }
    }
}

impl KeydoWidget for Editor {
    fn render(&self, area: Rect, buf: &mut ratatui::buffer::Buffer, ctx: &WidgetContext) {
        todo!()
    }
}
