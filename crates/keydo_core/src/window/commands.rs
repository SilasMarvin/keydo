use std::any::Any;

use crate::buffer::store::BufferHandle;
use crate::mode::ModeId;
use crate::selection::Selection;
use crate::tui::widget::DockPosition;
use crate::tui::widget::FloatingFocusEntry;
use crate::tui::widget::FloatingRenderEntry;
use crate::tui::widget::FocusEntry;
use crate::tui::widget::RenderEntry;
use crate::tui::widget::WidgetId;
use crate::window::FocusId;
use crate::window::listener::RunnableEventListener;

/// A type-erased, write-only reach closure: see [`WindowOp::WithWidget`].
pub type ReachFn = Box<dyn FnOnce(&mut dyn Any) + Send>;

/// Runtime-private queued mutation. Drained by
/// [`Window::apply_window_ops`](crate::window::Window::apply_window_ops).
pub enum WindowOp {
    AddDockedRender {
        widget_id: WidgetId,
        widget: RenderEntry,
        position: DockPosition,
        size: u16,
        priority: u8,
    },
    AddDockedFocus {
        focus_id: FocusId,
        widget: FocusEntry,
        position: DockPosition,
        size: u16,
        priority: u8,
    },
    AddFloatingRender {
        widget_id: WidgetId,
        widget: FloatingRenderEntry,
        z_index: u8,
    },
    AddFloatingFocus {
        focus_id: FocusId,
        widget: FloatingFocusEntry,
        z_index: u8,
    },
    SetMain {
        focus_id: FocusId,
        widget: FocusEntry,
    },
    RemoveWidget {
        widget_id: WidgetId,
    },
    SetFocus {
        focus_id: FocusId,
    },
    PushMode {
        focus_id: FocusId,
        mode: ModeId,
    },
    SetMode {
        focus_id: FocusId,
        mode: ModeId,
    },
    PopMode {
        focus_id: FocusId,
    },
    RegisterListener {
        event_type: std::any::TypeId,
        widget_id: WidgetId,
        widget_type: std::any::TypeId,
        listener: Box<dyn RunnableEventListener>,
    },
    UnregisterListener {
        event_type: std::any::TypeId,
        widget_id: WidgetId,
    },
    SetActiveBuffer {
        handle: BufferHandle,
    },
    SetActiveBufferWithSelection {
        handle: BufferHandle,
        selection: Selection,
    },
    /// Imperative reach: run a closure against a widget addressed by id. The
    /// closure receives the widget's `&mut dyn Any` (downcast happens in the
    /// typed `with_focus`/`with_render` wrappers). Deferred and write-only —
    /// it cannot return a value. No-op if the target id no longer resolves.
    WithWidget {
        widget_id: WidgetId,
        f: ReachFn,
    },
}
