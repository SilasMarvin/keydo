use std::sync::Arc;

use crate::action::ActionRegistry;
use crate::buffer::store::BufferStore;
use crate::config::GlobalConfig;
use crate::context::ExecutionContext;
use crate::dispatch::DispatchBus;
use crate::keymap::KeymapRegistry;
use crate::runtime::GlobalRuntime;
use crate::server::ServerSnapshot;
use crate::window::ImmediateWindowOps;
use crate::window::Window;
use crate::window::WindowSnapshot;
use crate::workspace::WorkspaceSnapshot;

/// A context passed to plugin event handlers.
/// Provides read-only access to state and allows firing new events.
pub struct PluginExecutionContext<'a> {
    buffers: Arc<BufferStore>,
    config: Arc<GlobalConfig>,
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
        buffers: Arc<BufferStore>,
        config: Arc<GlobalConfig>,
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
            config,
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

    fn buffers(&self) -> &Arc<BufferStore> {
        &self.buffers
    }

    fn config(&self) -> &Arc<GlobalConfig> {
        &self.config
    }

    fn runtime(&self) -> &Arc<GlobalRuntime> {
        &self.runtime
    }

    fn keymaps(&self) -> &Arc<KeymapRegistry> {
        &self.keymaps
    }

    fn server(&self) -> &ServerSnapshot {
        &self.server_snapshot
    }

    fn workspace(&self) -> &WorkspaceSnapshot<'_> {
        &self.workspace_snapshot
    }

    fn refresh_snapshot(&mut self) {
        // The pending-key context survives the refresh: it describes what
        // fired this execution, not the window's current state.
        let pending_keys = std::mem::take(&mut self.snapshot.pending_keys);
        self.snapshot = WindowSnapshot::new(self.window, pending_keys);
    }

    fn window(&mut self) -> Self::Ops<'_> {
        self.refresh_snapshot();
        ImmediateWindowOps::new(
            self.window,
            self.buffers.clone(),
            self.config.as_ref(),
            self.dispatch.clone(),
            self.snapshot.pending_keys.clone(),
        )
    }

    fn dispatch(&self) -> &DispatchBus {
        &self.dispatch
    }

    fn action_registry(&self) -> &ActionRegistry {
        self.action_registry
    }

    fn snapshot(&self) -> &WindowSnapshot {
        &self.snapshot
    }
}
