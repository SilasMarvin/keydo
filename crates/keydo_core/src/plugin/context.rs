use crate::buffer::BufferMap;
use crate::event::EventContext;
use crate::event::KeydoEvent;
use crate::mode::ModeStack;
use crate::settings::GlobalSettings;
use crate::window::ImmediateWindowOps;
use crate::window::Window;

/// A context passed to plugin event handlers.
/// Provides read-only access to state and allows firing new events.
pub struct PluginContext<'a> {
    pub buffers: &'a mut BufferMap,
    pub settings: &'a GlobalSettings,
    pub(crate) events: &'a mut EventContext,
    pub(crate) modes: &'a mut ModeStack,
    pub(crate) window: &'a mut Window,
}

impl<'a> PluginContext<'a> {
    pub fn new(
        window: &'a mut Window,
        buffers: &'a mut BufferMap,
        settings: &'a GlobalSettings,
        events: &'a mut EventContext,
        modes: &'a mut ModeStack,
    ) -> Self {
        Self { buffers, settings, events, modes, window }
    }

    pub fn window(&mut self) -> ImmediateWindowOps<'_> {
        ImmediateWindowOps::new(self.window, self.buffers, self.settings, self.events)
    }

    pub fn modes(&mut self) -> &mut ModeStack {
        self.modes
    }

    /// Fires a new event that will be processed in the current event loop.
    pub fn fire<E: KeydoEvent>(&mut self, payload: E::Payload)
    where
        E::Payload: Send + Sync + 'static,
    {
        self.events.fire::<E>(payload);
    }
}
