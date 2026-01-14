use std::sync::Arc;

use crate::action::ActionRegistry;
use crate::buffer::BufferMap;
use crate::context::ExecutionContext;
use crate::dispatch::DispatchBus;
use crate::runtime::GlobalRuntime;
use crate::server::ServerSnapshot;
use crate::settings::GlobalSettings;
use crate::window::ImmediateWindowOps;
use crate::window::Window;
use crate::window::WindowSnapshot;

/// A context passed to plugin event handlers.
/// Provides read-only access to state and allows firing new events.
pub struct PluginExecutionContext<'a> {
    buffers: &'a mut BufferMap,
    settings: &'a GlobalSettings,
    runtime: Arc<GlobalRuntime>,
    snapshot: WindowSnapshot,
    dispatch: DispatchBus,
    server_snapshot: ServerSnapshot,
    window: &'a mut Window,
    action_registry: &'a ActionRegistry,
}

impl<'a> PluginExecutionContext<'a> {
    pub fn new(
        window: &'a mut Window,
        buffers: &'a mut BufferMap,
        settings: &'a GlobalSettings,
        runtime: Arc<GlobalRuntime>,
        dispatch: DispatchBus,
        action_registry: &'a ActionRegistry,
        server_snapshot: ServerSnapshot,
    ) -> Self {
        let snapshot = WindowSnapshot::new(window);
        Self {
            buffers,
            settings,
            runtime,
            snapshot,
            dispatch,
            server_snapshot,
            window,
            action_registry,
        }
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

    fn runtime(&self) -> &GlobalRuntime {
        &self.runtime
    }

    fn window(&self) -> &WindowSnapshot {
        &self.snapshot
    }

    fn server(&self) -> &ServerSnapshot {
        &self.server_snapshot
    }

    fn refresh_snapshot(&mut self) {
        self.snapshot = WindowSnapshot::new(self.window);
    }

    fn window_ops(&mut self) -> Self::Ops<'_> {
        self.refresh_snapshot();
        ImmediateWindowOps::new(self.window, self.buffers, self.settings, self.dispatch.clone())
    }

    fn dispatch_bus(&self) -> &DispatchBus {
        &self.dispatch
    }

    fn action_registry(&self) -> &ActionRegistry {
        self.action_registry
    }
}
