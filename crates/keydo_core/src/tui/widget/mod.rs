use std::any::Any;

use cursor::Cursor;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;

use crate::action::ActionRegistry;
use crate::buffer::BufferMap;
use crate::event::EventContext;
use crate::event::KeydoEvent;
use crate::keymap::ParamsSource;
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

pub struct WidgetInputContext<'a> {
    pub buffers: &'a mut BufferMap,
    pub(crate) snapshot: WindowSnapshot,
    pub(crate) commands: &'a mut Vec<WindowCommand>,
    pub(crate) events: &'a mut EventContext,
    pub(crate) action_queue: &'a mut crate::action::ActionQueue,
    pub settings: &'a GlobalSettings,
    pub action_registry: &'a ActionRegistry,
}

impl<'a> WidgetInputContext<'a> {
    pub fn new(
        buffers: &'a mut BufferMap,
        snapshot: WindowSnapshot,
        commands: &'a mut Vec<WindowCommand>,
        settings: &'a GlobalSettings,
        events: &'a mut EventContext,
        action_queue: &'a mut crate::action::ActionQueue,
        action_registry: &'a ActionRegistry,
    ) -> Self {
        Self { buffers, snapshot, commands, settings, events, action_queue, action_registry }
    }

    pub fn window(&mut self) -> StagedWindowOps<'_> {
        StagedWindowOps::new(&mut self.snapshot, self.commands)
    }

    pub fn dispatch<A: crate::action::KeydoAction<Params = ()>>(&mut self)
    where
        A::Target: Send + Sync + 'static,
    {
        self.action_queue.push(crate::keymap::ActionInvocation {
            action: crate::action::ActionId::new(A::ID),
            params: ParamsSource::Unit,
            dispatch: crate::action::ActionDispatch::Focused,
        });
    }

    pub fn dispatch_with<A: crate::action::KeydoAction>(&mut self, params: A::Params)
    where
        A::Params: Send + Sync + 'static,
    {
        self.action_queue.push(crate::keymap::ActionInvocation {
            action: crate::action::ActionId::new(A::ID),
            params: ParamsSource::Static(std::sync::Arc::new(params)),
            dispatch: crate::action::ActionDispatch::Focused,
        });
    }

    pub fn dispatch_by_name(&mut self, action_id: impl Into<String>) -> anyhow::Result<()> {
        let id_str = action_id.into();
        let id = self
            .action_registry
            .find_id(id_str.as_str())
            .ok_or_else(|| anyhow::anyhow!("Unknown action id: {id_str}"))?;

        self.action_queue.push(crate::keymap::ActionInvocation {
            action: id,
            params: ParamsSource::Unit,
            dispatch: crate::action::ActionDispatch::Focused,
        });
        Ok(())
    }

    pub fn dispatch_command_line(&mut self, command_line: impl Into<String>) -> anyhow::Result<()> {
        let cmd = command_line.into();
        let Some(inv) = self.action_registry.parse_command_line(&cmd)? else {
            anyhow::bail!("No action matched command line: {cmd}");
        };
        self.action_queue.push(inv);
        Ok(())
    }

    /// Fires a new event that will be processed in the current event loop.
    pub fn fire<E: KeydoEvent>(&mut self, payload: E::Payload)
    where
        E::Payload: Send + Sync + 'static,
    {
        self.events.fire::<E>(payload);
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
    fn render(&mut self, area: Rect, buf: &mut Buffer, ctx: &mut WidgetRenderContext);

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
        _ctx: &mut WidgetInputContext,
    ) -> InputResult {
        InputResult::NotHandled
    }
}
