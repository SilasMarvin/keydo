use std::any::TypeId;

use ratatui::layout::Rect;

use crate::buffer::BufferId;
use crate::tui::widget::DockPosition;
use crate::tui::widget::KeydoWidget;
use crate::tui::widget::WidgetId;
use crate::window::listener::RunnableEventListener;

pub enum WindowCommand {
    AddDocked {
        widget_id: WidgetId,
        widget: Box<dyn KeydoWidget>,
        position: DockPosition,
        size: u16,
        priority: u8,
    },
    AddFloating {
        widget_id: WidgetId,
        widget: Box<dyn KeydoWidget>,
        z_index: u8,
        area_calc: Box<dyn Fn(Rect) -> Rect + Send + Sync + 'static>,
    },
    SetMain {
        widget_id: WidgetId,
        widget: Box<dyn KeydoWidget>,
    },
    RemoveWidget {
        widget_id: WidgetId,
    },
    SetFocus {
        widget_id: WidgetId,
        mode: crate::mode::ModeId,
    },
    ClearFocus,
    RegisterListener {
        event_type: TypeId,
        widget_id: WidgetId,
        widget_type: TypeId,
        listener: Box<dyn RunnableEventListener>,
    },
    UnregisterListener {
        event_type: TypeId,
        widget_id: WidgetId,
    },
    SetActiveBuffer {
        buffer_id: BufferId,
    },
}
