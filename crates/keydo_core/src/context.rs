use anyhow::Context as _;

use crate::action::ActionDispatch;
use crate::action::ActionInvocation;
use crate::action::ActionKind;
use crate::action::ActionQueue;
use crate::action::ActionRegistry;
use crate::action::KeydoAction;
use crate::event::EventQueue;
use crate::event::KeydoEvent;
use crate::keymap::ParamsSource;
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
    fn snapshot(&self) -> &WindowSnapshot;
    fn refresh_snapshot(&mut self);
    fn window_ops(&mut self) -> Self::Ops<'_>;
    fn event_queue(&mut self) -> &mut EventQueue;
    fn action_queue(&mut self) -> &mut ActionQueue;
    fn action_registry(&self) -> &ActionRegistry;

    // ---- Events ----
    fn fire<E: KeydoEvent>(&mut self, payload: E::Payload)
    where
        E::Payload: Send + Sync + 'static,
    {
        self.event_queue().fire::<E>(payload);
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

        self.action_queue().push(ActionInvocation {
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

        self.action_queue().push(ActionInvocation {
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
        self.action_queue().push(inv);
        Ok(())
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
