use crate::buffer::BufferMap;
use crate::context::ActionContext;
use crate::event::KeydoEvent;
use crate::tui::runtime::UiCommander;

/// A context passed to plugin event handlers.
/// Provides read-only access to state and allows firing new events.
pub struct PluginContext<'a> {
    pub ui: UiCommander<'a>,
    pub buffers: &'a mut BufferMap,
    pub(crate) actions: &'a mut ActionContext,
}

impl<'a> PluginContext<'a> {
    pub fn new(
        ui: UiCommander<'a>,
        buffers: &'a mut BufferMap,
        actions: &'a mut ActionContext,
    ) -> Self {
        Self { ui, buffers, actions }
    }

    /// Fires a new event that will be processed in the current event loop.
    pub fn fire<E: KeydoEvent>(&mut self, payload: E::Payload)
    where
        E::Payload: Send + Sync + 'static,
    {
        self.actions.fire::<E>(payload);
    }
}
