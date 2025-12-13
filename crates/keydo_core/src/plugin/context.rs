use crate::buffer::BufferMap;
use crate::event::ActionContext;
use crate::event::KeydoEvent;
use crate::settings::GlobalSettings;
use crate::window::ImmediateWindowOps;
use crate::window::Window;
use crate::window::WindowCommand;

/// A context passed to plugin event handlers.
/// Provides read-only access to state and allows firing new events.
pub struct PluginContext<'a> {
    pub buffers: &'a mut BufferMap,
    pub settings: &'a GlobalSettings,
    pub(crate) actions: &'a mut ActionContext,
    pub(crate) window: &'a mut Window,
    pub(crate) commands: &'a mut Vec<WindowCommand>,
}

impl<'a> PluginContext<'a> {
    pub fn new(
        window: &'a mut Window,
        commands: &'a mut Vec<WindowCommand>,
        buffers: &'a mut BufferMap,
        settings: &'a GlobalSettings,
        actions: &'a mut ActionContext,
    ) -> Self {
        Self { buffers, settings, actions, window, commands }
    }

    pub fn window(&mut self) -> ImmediateWindowOps<'_> {
        ImmediateWindowOps::new(
            self.window,
            self.buffers,
            self.settings,
            self.actions,
            self.commands,
        )
    }

    /// Fires a new event that will be processed in the current event loop.
    pub fn fire<E: KeydoEvent>(&mut self, payload: E::Payload)
    where
        E::Payload: Send + Sync + 'static,
    {
        self.actions.fire::<E>(payload);
    }
}
