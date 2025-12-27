use std::sync::Arc;

use anyhow::Context as _;
use parking_lot::RwLock;
use url::Url;

use crate::action::ActionDispatch;
use crate::action::ActionInvocation;
use crate::action::ActionKind;
use crate::action::ActionRegistry;
use crate::action::KeydoAction;
use crate::buffer::Buffer;
use crate::buffer::BufferError;
use crate::buffer::OpenedBuffer;
use crate::dispatch::DispatchBus;
use crate::event::KeydoEvent;
use crate::keymap::ParamsSource;
use crate::server::ServerId;
use crate::server::ServerSnapshot;
use crate::settings::GlobalSettings;
use crate::window::WindowOps;
use crate::window::WindowSnapshot;

// TODO: Add snafu context error type here and use it for every method in ExecutionContext

/// Common runtime surface for all execution contexts (plugin, widget input, keybind).
pub trait ExecutionContext {
    /// Immediate or staged window ops, depending on the caller.
    type Ops<'a>: WindowOps
    where
        Self: 'a;

    fn buffers_mut(&mut self) -> &mut crate::buffer::BufferMap;
    fn settings(&self) -> &GlobalSettings;
    fn window(&self) -> &WindowSnapshot;
    fn server(&self) -> &ServerSnapshot;
    fn server_id(&self) -> ServerId {
        self.server().id
    }
    fn refresh_snapshot(&mut self);
    fn window_ops(&mut self) -> Self::Ops<'_>;
    fn dispatch_bus(&self) -> &DispatchBus;
    fn action_registry(&self) -> &ActionRegistry;

    // ---- Events ----
    fn dispatch_event<E: KeydoEvent>(&mut self, payload: E::Payload)
    where
        E::Payload: Send + Sync + 'static,
    {
        self.dispatch_bus().dispatch_event::<E>(payload);
    }

    // ---- Actions ----
    fn dispatch_action<A: KeydoAction<Params = ()>>(&mut self) -> anyhow::Result<()>
    where
        A::Target: Send + Sync + 'static,
    {
        self.dispatch_action_to::<A>(None)
    }

    fn dispatch_action_to<A: KeydoAction<Params = ()>>(
        &mut self,
        dispatch: Option<ActionDispatch>,
    ) -> anyhow::Result<()>
    where
        A::Target: Send + Sync + 'static,
    {
        self.dispatch_action_with_to::<A>((), dispatch)
    }

    fn dispatch_action_with<A: KeydoAction>(&mut self, params: A::Params) -> anyhow::Result<()>
    where
        A::Params: Send + Sync + 'static,
    {
        self.dispatch_action_with_to::<A>(params, None)
    }

    fn dispatch_action_with_to<A: KeydoAction>(
        &mut self,
        params: A::Params,
        dispatch: Option<ActionDispatch>,
    ) -> anyhow::Result<()>
    where
        A::Params: Send + Sync + 'static,
    {
        let registry = self.action_registry();
        let action_id = crate::action::ActionId::new(A::ID);
        let registered =
            registry.get(&action_id).with_context(|| format!("Unknown action id: {}", A::ID))?;
        let dispatch = pick_dispatch(registered.kind(), registered.dispatch, dispatch)?;

        self.dispatch_bus().dispatch_action(ActionInvocation {
            action: action_id,
            params: ParamsSource::Static(std::sync::Arc::new(params)),
            dispatch,
        });
        Ok(())
    }

    fn dispatch_action_by_name(&mut self, action_id: impl Into<String>) -> anyhow::Result<()> {
        self.dispatch_action_by_name_to(action_id, None)
    }

    fn dispatch_action_by_name_to(
        &mut self,
        action_id: impl Into<String>,
        dispatch: Option<ActionDispatch>,
    ) -> anyhow::Result<()> {
        let id_str: String = action_id.into();
        let registry = self.action_registry();
        let Some(id) = registry.find_id(&id_str) else {
            anyhow::bail!("Unknown action id: {id_str}");
        };
        let registered = registry
            .get(&id)
            .with_context(|| format!("Action {id_str} resolved to missing registration"))?;
        let dispatch = pick_dispatch(registered.kind(), registered.dispatch, dispatch)?;

        self.dispatch_bus().dispatch_action(ActionInvocation {
            action: id,
            params: ParamsSource::Unit,
            dispatch,
        });
        Ok(())
    }

    fn dispatch_command_line(&mut self, command_line: impl Into<String>) -> anyhow::Result<()> {
        self.dispatch_command_line_to(command_line, None)
    }

    fn dispatch_command_line_to(
        &mut self,
        command_line: impl Into<String>,
        dispatch: Option<ActionDispatch>,
    ) -> anyhow::Result<()> {
        let cmd = command_line.into();
        let Some(mut inv) = self.action_registry().parse_command_line(&cmd)? else {
            return Ok(());
        };
        let registered = self
            .action_registry()
            .get(&inv.action)
            .with_context(|| format!("Action {:?} missing registration", inv.action))?;
        inv.dispatch = pick_dispatch(registered.kind(), registered.dispatch, dispatch)?;
        self.dispatch_bus().dispatch_action(inv);
        Ok(())
    }

    fn open_buffer_from_url(&mut self, url: Url) -> Result<crate::buffer::BufferId, BufferError> {
        let buffer = Buffer::new_from_url(url)?;
        let buffer_id = buffer.id;
        let buffer_arc = Arc::new(RwLock::new(buffer));
        self.buffers_mut().insert(buffer_id, Arc::clone(&buffer_arc));
        self.dispatch_event::<OpenedBuffer>(buffer_id);
        self.window_ops().set_active_buffer(buffer_id);
        Ok(buffer_id)
    }
}

fn pick_dispatch(
    kind: &ActionKind,
    registered_default: ActionDispatch,
    override_dispatch: Option<ActionDispatch>,
) -> anyhow::Result<ActionDispatch> {
    let candidate = override_dispatch.unwrap_or(registered_default);
    match (kind, candidate) {
        (ActionKind::Plugin, ActionDispatch::Plugin) => Ok(candidate),
        (ActionKind::Plugin, other) => {
            anyhow::bail!("Dispatch {:?} invalid for plugin action (expected Plugin)", other)
        }
        (ActionKind::Widget { .. }, ActionDispatch::Plugin) => {
            anyhow::bail!("Dispatch Plugin invalid for widget action")
        }
        (ActionKind::Widget { .. }, _) => Ok(candidate),
    }
}
