use std::any::Any;
use std::any::TypeId;

use cursor::Cursor;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;

use crate::action::ActionRegistry;
use crate::buffer::BufferMap;
use crate::context::ExecutionContext;
use crate::event::EventQueue;
use crate::settings::GlobalSettings;
use crate::term::InputResult;
use crate::term::TerminalInput;
use crate::window::ActiveWidget;
use crate::window::StagedWindowOps;
use crate::window::WindowCommand;
use crate::window::WindowSnapshot;

pub mod cursor;
pub mod editor;
pub mod input_line;

// TODO: add an events mod with Closed, Opened (or better names if possible)
// These will be broadcasted from the window automatically

pub type WidgetId = u64;

pub struct InputContext<'a> {
    buffers: &'a mut BufferMap,
    snapshot: WindowSnapshot,
    commands: &'a mut Vec<WindowCommand>,
    events: &'a mut EventQueue,
    action_queue: &'a mut crate::action::ActionQueue,
    settings: &'a GlobalSettings,
    action_registry: &'a ActionRegistry,
}

impl<'a> InputContext<'a> {
    pub fn new(
        buffers: &'a mut BufferMap,
        snapshot: WindowSnapshot,
        commands: &'a mut Vec<WindowCommand>,
        settings: &'a GlobalSettings,
        events: &'a mut EventQueue,
        action_queue: &'a mut crate::action::ActionQueue,
        action_registry: &'a ActionRegistry,
    ) -> Self {
        Self { buffers, snapshot, commands, settings, events, action_queue, action_registry }
    }
}

impl ExecutionContext for InputContext<'_> {
    type Ops<'a>
        = StagedWindowOps<'a>
    where
        Self: 'a;

    fn buffers_mut(&mut self) -> &mut BufferMap {
        self.buffers
    }

    fn settings(&self) -> &GlobalSettings {
        self.settings
    }

    fn snapshot(&self) -> &WindowSnapshot {
        &self.snapshot
    }

    fn refresh_snapshot(&mut self) {
        // staged ops already mutate the local snapshot; nothing to refresh.
    }

    fn window_ops(&mut self) -> Self::Ops<'_> {
        StagedWindowOps::new(&mut self.snapshot, self.commands)
    }

    fn event_queue(&mut self) -> &mut EventQueue {
        self.events
    }

    fn action_queue(&mut self) -> &mut crate::action::ActionQueue {
        self.action_queue
    }

    fn action_registry(&self) -> &ActionRegistry {
        self.action_registry
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct WidgetRenderInfo {
    pub id: WidgetId,
    pub widget_type: TypeId,
}

pub struct RenderContext<'a> {
    pub buffers: &'a BufferMap,
    pub snapshot: WindowSnapshot,
    pub settings: &'a GlobalSettings,
    current_widget: WidgetRenderInfo,
}

impl<'a> RenderContext<'a> {
    pub fn new(
        buffers: &'a BufferMap,
        snapshot: WindowSnapshot,
        settings: &'a GlobalSettings,
        current_widget: WidgetRenderInfo,
    ) -> Self {
        Self { buffers, snapshot, settings, current_widget }
    }

    pub fn buffers(&self) -> &BufferMap {
        self.buffers
    }

    pub fn snapshot(&self) -> &WindowSnapshot {
        &self.snapshot
    }

    pub fn settings(&self) -> &GlobalSettings {
        self.settings
    }

    pub fn current_widget(&self) -> WidgetRenderInfo {
        self.current_widget
    }

    pub(crate) fn set_current_widget(&mut self, widget: WidgetRenderInfo) {
        self.current_widget = widget;
    }
}

pub struct FocusRenderContext<'a> {
    pub buffers: &'a BufferMap,
    pub snapshot: WindowSnapshot,
    pub settings: &'a GlobalSettings,
    current_widget: ActiveWidget,
}

impl<'a> FocusRenderContext<'a> {
    pub fn new(
        buffers: &'a BufferMap,
        snapshot: WindowSnapshot,
        settings: &'a GlobalSettings,
        current_widget: ActiveWidget,
    ) -> Self {
        Self { buffers, snapshot, settings, current_widget }
    }

    pub fn buffers(&self) -> &BufferMap {
        self.buffers
    }

    pub fn snapshot(&self) -> &WindowSnapshot {
        &self.snapshot
    }

    pub fn settings(&self) -> &GlobalSettings {
        self.settings
    }

    pub fn current_widget(&self) -> ActiveWidget {
        self.current_widget
    }

    pub(crate) fn set_current_widget(&mut self, widget: ActiveWidget) {
        self.current_widget = widget;
    }
}

pub enum DockPosition {
    Top,
    Bottom,
    Left,
    Right,
}

pub struct DockedWidget {
    pub widget: WidgetNode,
    pub position: DockPosition,
    pub size: u16,    // Determines width / height following DockerPosition
    pub priority: u8, // Determines order (e.g., outer bar vs inner bar)
}

impl DockedWidget {
    pub fn new(widget: WidgetNode, position: DockPosition, size: u16, priority: u8) -> Self {
        Self { widget, position, size, priority }
    }
}

pub struct FloatingWidget {
    pub widget: WidgetNode,
    pub z_index: u8,
    // Calculate position relative to screen
    pub area_calc: Box<dyn Fn(Rect) -> Rect + Send + Sync + 'static>,
}

pub enum WidgetNode {
    Render(Box<dyn RenderWidget>),
    Focus(Box<dyn FocusWidget>),
}

impl WidgetNode {
    pub fn is_focusable(&self) -> bool {
        matches!(self, WidgetNode::Focus(_))
    }

    pub fn widget_type_id(&self) -> TypeId {
        match self {
            WidgetNode::Render(widget) => widget.as_any().type_id(),
            WidgetNode::Focus(widget) => widget.as_any().type_id(),
        }
    }

    pub fn as_any(&self) -> &dyn Any {
        match self {
            WidgetNode::Render(widget) => widget.as_any(),
            WidgetNode::Focus(widget) => widget.as_any(),
        }
    }

    pub fn as_any_mut(&mut self) -> &mut dyn Any {
        match self {
            WidgetNode::Render(widget) => widget.as_any_mut(),
            WidgetNode::Focus(widget) => widget.as_any_mut(),
        }
    }

    pub fn as_render_mut(&mut self) -> Option<&mut dyn RenderWidget> {
        match self {
            WidgetNode::Render(widget) => Some(&mut **widget),
            WidgetNode::Focus(_) => None,
        }
    }

    pub fn as_focus_mut(&mut self) -> Option<&mut dyn FocusWidget> {
        match self {
            WidgetNode::Focus(widget) => Some(&mut **widget),
            WidgetNode::Render(_) => None,
        }
    }

    pub fn as_focus(&self) -> Option<&dyn FocusWidget> {
        match self {
            WidgetNode::Focus(widget) => Some(&**widget),
            WidgetNode::Render(_) => None,
        }
    }
}

pub trait RenderWidget: Any + Send + Sync + 'static {
    fn render(&mut self, area: Rect, buf: &mut Buffer, ctx: &RenderContext);
    fn as_any(&self) -> &dyn Any;
    fn as_any_mut(&mut self) -> &mut dyn Any;
}

pub trait FocusWidget: Any + Send + Sync + 'static {
    fn render(&mut self, area: Rect, buf: &mut Buffer, ctx: &FocusRenderContext);
    fn as_any(&self) -> &dyn Any;
    fn as_any_mut(&mut self) -> &mut dyn Any;

    fn on_focus(&mut self) {}

    fn on_blur(&mut self) {}

    fn cursor(&self, _area: Rect, _ctx: &FocusRenderContext) -> Option<Cursor> {
        None
    }

    fn handle_input(&mut self, _input: &TerminalInput, _ctx: &mut InputContext) -> InputResult {
        InputResult::NotHandled
    }
}
