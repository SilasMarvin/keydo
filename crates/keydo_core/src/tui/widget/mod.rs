use std::any::Any;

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

pub struct WidgetInputContext<'a> {
    buffers: &'a mut BufferMap,
    snapshot: WindowSnapshot,
    commands: &'a mut Vec<WindowCommand>,
    events: &'a mut EventQueue,
    action_queue: &'a mut crate::action::ActionQueue,
    settings: &'a GlobalSettings,
    action_registry: &'a ActionRegistry,
}

impl<'a> WidgetInputContext<'a> {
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

impl ExecutionContext for WidgetInputContext<'_> {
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

pub struct WidgetRenderContext<'a> {
    pub buffers: &'a BufferMap,
    pub snapshot: WindowSnapshot,
    pub settings: &'a GlobalSettings,
    current_widget: ActiveWidget,
}

impl<'a> WidgetRenderContext<'a> {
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
    pub widget: Box<dyn KeydoWidget>,
    pub position: DockPosition,
    pub size: u16,    // Determines width / height following DockerPosition
    pub priority: u8, // Determines order (e.g., outer bar vs inner bar)
}

impl DockedWidget {
    pub fn new(
        widget: Box<dyn KeydoWidget>,
        position: DockPosition,
        size: u16,
        priority: u8,
    ) -> Self {
        Self { widget, position, size, priority }
    }
}

pub struct FloatingWidget {
    pub widget: Box<dyn KeydoWidget>,
    pub z_index: u8,
    // Calculate position relative to screen
    pub area_calc: Box<dyn Fn(Rect) -> Rect + Send + Sync + 'static>,
}

pub trait KeydoWidget: Any + Send + Sync + 'static {
    fn render(&mut self, area: Rect, buf: &mut Buffer, ctx: &WidgetRenderContext);

    fn is_focusable(&self) -> bool {
        false
    }

    fn on_focus(&mut self) {}

    fn on_blur(&mut self) {}

    fn cursor(&self, _area: Rect, _ctx: &WidgetRenderContext) -> Option<Cursor> {
        None
    }

    fn handle_input(
        &mut self,
        _input: &TerminalInput,
        _ctx: &mut WidgetInputContext,
    ) -> InputResult {
        InputResult::NotHandled
    }
}
