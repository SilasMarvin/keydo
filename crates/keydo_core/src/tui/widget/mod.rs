use std::any::Any;

use cursor::Cursor;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;

use crate::buffer::BufferMap;
use crate::event::ActionContext;
use crate::event::KeydoEvent;
use crate::settings::GlobalSettings;
use crate::term::InputResult;
use crate::term::TerminalInput;
use crate::window::StagedWindowOps;
use crate::window::WindowCommand;
use crate::window::WindowId;
use crate::window::WindowSnapshot;

pub mod cursor;
pub mod editor;

// TODO: add an events mod with Closed, Opened (or better names if possible)
// These will be broadcasted from the window automatically

pub type WidgetId = u64;

pub struct WidgetEventContext<'a> {
    pub buffers: &'a mut BufferMap,
    pub(crate) snapshot: WindowSnapshot,
    pub(crate) commands: &'a mut Vec<WindowCommand>,
    pub(crate) actions: &'a mut ActionContext,
    pub settings: &'a GlobalSettings,
}

impl<'a> WidgetEventContext<'a> {
    pub fn new(
        buffers: &'a mut BufferMap,
        snapshot: WindowSnapshot,
        commands: &'a mut Vec<WindowCommand>,
        settings: &'a GlobalSettings,
        actions: &'a mut ActionContext,
    ) -> Self {
        Self { buffers, snapshot, commands, settings, actions }
    }

    pub fn window(&mut self) -> StagedWindowOps<'_> {
        StagedWindowOps::new(&mut self.snapshot, self.commands)
    }

    /// Fires a new event that will be processed in the current event loop.
    pub fn fire<E: KeydoEvent>(&mut self, payload: E::Payload)
    where
        E::Payload: Send + Sync + 'static,
    {
        self.actions.fire::<E>(payload);
    }
}

pub struct WidgetRenderContext<'a> {
    pub buffers: &'a BufferMap,
    pub window_id: WindowId,
    pub window_size: (u16, u16),
    pub settings: &'a GlobalSettings,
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
    fn render(&self, area: Rect, buf: &mut Buffer, ctx: &mut WidgetRenderContext);

    fn is_focusable(&self) -> bool {
        false
    }

    fn on_focus(&mut self) {}

    fn on_blur(&mut self) {}

    fn cursor(&self, _area: Rect) -> Option<Cursor> {
        None
    }

    fn handle_input(
        &mut self,
        _input: &TerminalInput,
        _ctx: &mut WidgetEventContext,
    ) -> InputResult {
        InputResult::NotHandled
    }
}
