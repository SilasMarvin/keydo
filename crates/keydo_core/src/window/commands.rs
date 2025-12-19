use std::any::TypeId;

use ratatui::layout::Rect;

use crate::buffer::BufferId;
use crate::tui::widget::DockPosition;
use crate::tui::widget::FocusEntry;
use crate::tui::widget::RenderEntry;
use crate::tui::widget::WidgetId;
use crate::window::listener::RunnableEventListener;

pub enum WindowCommand {
    AddDockedRender {
        widget_id: WidgetId,
        widget: RenderEntry,
        position: DockPosition,
        size: u16,
        priority: u8,
    },
    AddDockedFocus {
        widget_id: WidgetId,
        widget: FocusEntry,
        position: DockPosition,
        size: u16,
        priority: u8,
    },
    AddFloatingRender {
        widget_id: WidgetId,
        widget: RenderEntry,
        z_index: u8,
        area_calc: Box<dyn Fn(Rect) -> Rect + Send + Sync + 'static>,
    },
    AddFloatingFocus {
        widget_id: WidgetId,
        widget: FocusEntry,
        z_index: u8,
        area_calc: Box<dyn Fn(Rect) -> Rect + Send + Sync + 'static>,
    },
    SetMainRender {
        widget_id: WidgetId,
        widget: RenderEntry,
    },
    SetMainFocus {
        widget_id: WidgetId,
        widget: FocusEntry,
    },
    RemoveWidget {
        widget_id: WidgetId,
    },
    SetFocus {
        widget_id: WidgetId,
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
