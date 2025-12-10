use keydo_core::buffer::BufferMap;
use keydo_core::context::ActionContext;
use keydo_core::event::KeydoEvent;
use keydo_core::window::Window;

/// A context passed to plugin event handlers.
/// Provides read-only access to state and allows firing new events.
pub struct PluginContext<'a> {
    pub window: &'a mut Window,
    pub buffers: &'a BufferMap,
    pub(crate) actions: &'a mut ActionContext,
}

impl<'a> PluginContext<'a> {
    pub fn new(
        window: &'a mut Window,
        buffers: &'a mut BufferMap,
        actions: &'a mut ActionContext,
    ) -> Self {
        Self { window, buffers, actions }
    }

    /// Fires a new event that will be processed in the current event loop.
    pub fn fire<E: KeydoEvent>(&mut self, payload: E::Payload)
    where
        E::Payload: Send + Sync + 'static,
    {
        self.actions.fire::<E>(payload);
    }
}
