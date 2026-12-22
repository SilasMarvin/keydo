//! Preview of a buffer already open in the store.
use std::sync::Arc;

use keydo_core::buffer::BufferId;
use keydo_core::context::Ctx;
use keydo_core::context::CtxMut;
use keydo_core::context::CtxScope;
use keydo_core::context::InWindow;
use keydo_core::plugin::deps::ratatui::buffer::Buffer;
use keydo_core::plugin::deps::ratatui::layout::Rect;
use keydo_core::plugin::deps::ratatui::widgets::Paragraph;
use keydo_core::plugin::deps::ratatui::widgets::Widget;
use keydo_core::selection::Selection;
use keydo_core::tui::widget::document::Document;
use keydo_core::tui::widget::document::builder::DocumentBuilder;

use crate::PickerItem;
use crate::PreviewWidget;
use crate::preview::frame;

#[derive(Default)]
enum PreviewState {
    #[default]
    Idle,
    NoMatches,
    Pending(BufferTarget),
    Closed,
    /// Holds no handle, so the previewed buffer can still be removed.
    Ready(Document),
}

/// A buffer to preview, and a selection to show centered in it.
pub struct BufferTarget {
    pub buffer: BufferId,
    pub selection: Option<Selection>,
}

impl BufferTarget {
    pub fn new(buffer: BufferId, selection: Option<Selection>) -> Self {
        Self { buffer, selection }
    }
}

pub struct BufferPreviewWidget<T: PickerItem> {
    item_to_target: Box<dyn Fn(&T) -> BufferTarget + Send + Sync + 'static>,
    state: PreviewState,
}

impl<T: PickerItem> BufferPreviewWidget<T> {
    /// Takes in what the last load finished, once it has.
    fn take_update<S: CtxScope>(&mut self, ctx: Ctx<'_, S>) {
        let PreviewState::Pending(target) = &self.state else { return };
        self.state = match ctx.buffers().get(target.buffer) {
            Some(buffer) => {
                let builder = DocumentBuilder::new(buffer, Arc::clone(ctx.layouts()));
                let builder = match target.selection.clone() {
                    Some(selection) => builder.selection(selection).center_on_selection(),
                    None => builder,
                };
                PreviewState::Ready(builder.build())
            }
            None => PreviewState::Closed,
        };
    }

    pub fn new(item_to_target: Box<dyn Fn(&T) -> BufferTarget + Send + Sync + 'static>) -> Self {
        Self { item_to_target, state: PreviewState::Idle }
    }
}

impl<T: PickerItem> PreviewWidget<T> for BufferPreviewWidget<T> {
    fn update_selected_item(&mut self, item: Option<T>, query: &str) {
        self.state = match item {
            Some(item) => PreviewState::Pending((self.item_to_target)(&item)),
            None if query.is_empty() => PreviewState::Idle,
            None => PreviewState::NoMatches,
        };
    }

    fn render(&self, area: Rect, buf: &mut Buffer, ctx: Ctx<'_, InWindow>) {
        let preview_area = frame(ctx.runtime().theme()).inner(area);
        frame(ctx.runtime().theme()).render(area, buf);

        match &self.state {
            PreviewState::Idle => Paragraph::new("No selection.").render(preview_area, buf),
            PreviewState::NoMatches => Paragraph::new("No matches.").render(preview_area, buf),
            PreviewState::Pending(_) => {}
            PreviewState::Closed => Paragraph::new("Buffer closed.").render(preview_area, buf),
            PreviewState::Ready(document) => {
                document.laid(preview_area, None, ctx).paint(buf, None)
            }
        }
    }

    fn settle(&mut self, area: Option<Rect>, ctx: &mut CtxMut<'_, InWindow>) {
        self.take_update(ctx.read_only());
        if let PreviewState::Ready(document) = &mut self.state {
            document.clamp_selection();
            if let Some(area) = area {
                document.settle_view(
                    frame(ctx.runtime().theme()).inner(area),
                    None,
                    ctx.read_only(),
                );
            }
        }
    }
}
