use crate::action::ActionRegistry;
use crate::buffer::BufferMap;
use crate::context::ExecutionContext;
use crate::event::EventQueue;
use crate::settings::GlobalSettings;
use crate::window::ImmediateWindowOps;
use crate::window::Window;
use crate::window::WindowSnapshot;

/// A context passed to plugin event handlers.
/// Provides read-only access to state and allows firing new events.
pub struct PluginExecutionContext<'a> {
    buffers: &'a mut BufferMap,
    settings: &'a GlobalSettings,
    snapshot: WindowSnapshot,
    events: &'a mut EventQueue,
    action_queue: &'a mut crate::action::ActionQueue,
    window: &'a mut Window,
    action_registry: &'a ActionRegistry,
}

impl<'a> PluginExecutionContext<'a> {
    pub fn new(
        window: &'a mut Window,
        buffers: &'a mut BufferMap,
        settings: &'a GlobalSettings,
        events: &'a mut EventQueue,
        action_queue: &'a mut crate::action::ActionQueue,
        action_registry: &'a ActionRegistry,
    ) -> Self {
        let snapshot = WindowSnapshot::new(window);
        Self { buffers, settings, snapshot, events, action_queue, window, action_registry }
    }
}

impl ExecutionContext for PluginExecutionContext<'_> {
    type Ops<'a>
        = ImmediateWindowOps<'a>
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
        self.snapshot = WindowSnapshot::new(self.window);
    }

    fn window_ops(&mut self) -> Self::Ops<'_> {
        self.refresh_snapshot();
        ImmediateWindowOps::new(self.window, self.buffers, self.settings, self.events)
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
