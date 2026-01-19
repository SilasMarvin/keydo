use std::sync::Arc;

use crate::action::ActionRegistry;
use crate::buffer::BufferMap;
use crate::context::ExecutionContext;
use crate::dispatch::DispatchBus;
use crate::keymap::KeymapRegistry;
use crate::runtime::GlobalRuntime;
use crate::server::ServerSnapshot;
use crate::settings::GlobalSettings;
use crate::window::ImmediateWindowOps;
use crate::window::Window;
use crate::window::WindowSnapshot;
use crate::workspace::WorkspaceSnapshot;

/// A context passed to plugin event handlers.
/// Provides read-only access to state and allows firing new events.
pub struct PluginExecutionContext<'a> {
    buffers: &'a mut BufferMap,
    settings: Arc<GlobalSettings>,
    runtime: Arc<GlobalRuntime>,
    snapshot: WindowSnapshot,
    dispatch: DispatchBus,
    server_snapshot: ServerSnapshot,
    workspace_snapshot: WorkspaceSnapshot<'a>,
    window: &'a mut Window,
    action_registry: &'a ActionRegistry,
    keymaps: Arc<KeymapRegistry>,
}

impl<'a> PluginExecutionContext<'a> {
    pub fn new(
        window: &'a mut Window,
        buffers: &'a mut BufferMap,
        settings: Arc<GlobalSettings>,
        runtime: Arc<GlobalRuntime>,
        dispatch: DispatchBus,
        action_registry: &'a ActionRegistry,
        keymaps: Arc<KeymapRegistry>,
        server_snapshot: ServerSnapshot,
        snapshot: WindowSnapshot,
        workspace_snapshot: WorkspaceSnapshot<'a>,
    ) -> Self {
        Self {
            buffers,
            settings,
            runtime,
            snapshot,
            dispatch,
            server_snapshot,
            workspace_snapshot,
            window,
            action_registry,
            keymaps,
        }
    }
}

impl ExecutionContext for PluginExecutionContext<'_> {
    type Ops<'a>
        = ImmediateWindowOps<'a>
    where
        Self: 'a;

    fn buffers(&self) -> &BufferMap {
        self.buffers
    }

    fn buffers_mut(&mut self) -> &mut BufferMap {
        self.buffers
    }

    fn settings(&self) -> &Arc<GlobalSettings> {
        &self.settings
    }

    fn runtime(&self) -> &Arc<GlobalRuntime> {
        &self.runtime
    }

    fn keymaps(&self) -> &Arc<KeymapRegistry> {
        &self.keymaps
    }

    fn window(&self) -> &WindowSnapshot {
        &self.snapshot
    }

    fn server(&self) -> &ServerSnapshot {
        &self.server_snapshot
    }

    fn workspace(&self) -> &WorkspaceSnapshot<'_> {
        &self.workspace_snapshot
    }

    fn refresh_snapshot(&mut self) {
        self.snapshot = WindowSnapshot::new(self.window);
    }

    fn window_ops(&mut self) -> Self::Ops<'_> {
        self.refresh_snapshot();
        ImmediateWindowOps::new(
            self.window,
            self.buffers,
            self.settings.as_ref(),
            self.dispatch.clone(),
        )
    }

    fn dispatch(&self) -> &DispatchBus {
        &self.dispatch
    }

    fn action_registry(&self) -> &ActionRegistry {
        self.action_registry
    }
}
