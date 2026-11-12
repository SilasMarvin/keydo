//! Preview of a buffer already open in the store.
use std::sync::Arc;

use keydo_core::buffer::BufferId;
use keydo_core::context::ExecutionContext;
use keydo_core::plugin::deps::ratatui::buffer::Buffer;
use keydo_core::plugin::deps::ratatui::layout::Rect;
use keydo_core::plugin::deps::ratatui::widgets::Block;
use keydo_core::plugin::deps::ratatui::widgets::Borders;
use keydo_core::plugin::deps::ratatui::widgets::Paragraph;
use keydo_core::plugin::deps::ratatui::widgets::Widget;
use keydo_core::selection::Selection;
use keydo_core::tui::widget::CurrentWidgetContext;
use keydo_core::tui::widget::Renderable;
use keydo_core::tui::widget::Seat;
use keydo_core::tui::widget::ViewContext;
use keydo_core::tui::widget::document::Document;
use keydo_core::tui::widget::document::builder::DocumentBuilder;

use crate::PickerItem;
use crate::PreviewWidget;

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
    pub fn new(item_to_target: Box<dyn Fn(&T) -> BufferTarget + Send + Sync + 'static>) -> Self {
        Self { item_to_target, state: PreviewState::Idle }
    }
}

impl<T: PickerItem> PreviewWidget<T> for BufferPreviewWidget<T> {
    fn settle_in(&mut self, seat: &Seat) {
        if let PreviewState::Ready(document) = &mut self.state {
            document.settle_view(&seat.at(frame().inner(seat.area)));
        }
    }

    fn update_selected_item(&mut self, item: Option<T>, query: &str) {
        self.state = match item {
            Some(item) => PreviewState::Pending((self.item_to_target)(&item)),
            None if query.is_empty() => PreviewState::Idle,
            None => PreviewState::NoMatches,
        };
    }

    fn apply_update(&mut self, ctx: &mut dyn ExecutionContext) {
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
}

/// The border the preview is drawn in.
fn frame() -> Block<'static> {
    Block::default().borders(Borders::ALL).title("Preview")
}

impl<T: PickerItem> Renderable for BufferPreviewWidget<T> {
    fn render(
        &self,
        area: Rect,
        buf: &mut Buffer,
        ctx: &ViewContext,
        _current_widget_context: CurrentWidgetContext,
    ) {
        let preview_area = frame().inner(area);
        frame().render(area, buf);

        match &self.state {
            PreviewState::Idle => Paragraph::new("No selection.").render(preview_area, buf),
            PreviewState::NoMatches => Paragraph::new("No matches.").render(preview_area, buf),
            PreviewState::Pending(_) => {}
            PreviewState::Closed => Paragraph::new("Buffer closed.").render(preview_area, buf),
            PreviewState::Ready(document) => {
                document.laid(&ctx.seat(preview_area)).paint(buf, ctx, None)
            }
        }
    }

    fn settle(
        &mut self,
        _ctx: &mut dyn ExecutionContext,
        _current_widget_context: CurrentWidgetContext,
    ) {
        if let PreviewState::Ready(document) = &mut self.state {
            document.clamp_selection();
        }
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
}
