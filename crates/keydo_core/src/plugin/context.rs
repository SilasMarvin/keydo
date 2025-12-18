use crate::action::ActionRegistry;
use crate::buffer::BufferMap;
use crate::event::EventContext;
use crate::keymap::ParamsSource;
use crate::mode::Mode;
use crate::mode::ModeId;
use crate::settings::GlobalSettings;
use crate::window::ImmediateWindowOps;
use crate::window::WidgetHandle;
use crate::window::Window;

/// A context passed to plugin event handlers.
/// Provides read-only access to state and allows firing new events.
pub struct PluginExecutionContext<'a> {
    pub buffers: &'a mut BufferMap,
    pub settings: &'a GlobalSettings,
    pub(crate) events: &'a mut EventContext,
    pub(crate) action_queue: &'a mut crate::action::ActionQueue,
    pub(crate) window: &'a mut Window,
    pub action_registry: &'a ActionRegistry,
}

impl<'a> PluginExecutionContext<'a> {
    pub fn new(
        window: &'a mut Window,
        buffers: &'a mut BufferMap,
        settings: &'a GlobalSettings,
        events: &'a mut EventContext,
        action_queue: &'a mut crate::action::ActionQueue,
        action_registry: &'a ActionRegistry,
    ) -> Self {
        Self { buffers, settings, events, action_queue, window, action_registry }
    }

    pub fn window(&mut self) -> ImmediateWindowOps<'_> {
        ImmediateWindowOps::new(self.window, self.buffers, self.settings, self.events)
    }

    pub fn dispatch_action<A: crate::action::KeydoAction<Params = ()>>(&mut self)
    where
        A::Target: Send + Sync + 'static,
    {
        self.action_queue.push(crate::keymap::ActionInvocation {
            action: crate::action::ActionId::new(A::ID),
            params: ParamsSource::Unit,
            dispatch: crate::action::ActionDispatch::Plugin,
        });
    }

    pub fn dispatch_action_with<A: crate::action::KeydoAction>(&mut self, params: A::Params)
    where
        A::Params: Send + Sync + 'static,
    {
        self.action_queue.push(crate::keymap::ActionInvocation {
            action: crate::action::ActionId::new(A::ID),
            params: ParamsSource::Static(std::sync::Arc::new(params)),
            dispatch: crate::action::ActionDispatch::Plugin,
        });
    }

    pub fn dispatch_action_by_name(&mut self, action_id: impl Into<String>) -> anyhow::Result<()> {
        let id_str: String = action_id.into();
        let Some(id) = self.action_registry.find_id(&id_str) else {
            anyhow::bail!("Unknown action id: {id_str}");
        };
        self.action_queue.push(crate::keymap::ActionInvocation {
            action: id,
            params: ParamsSource::Unit,
            dispatch: crate::action::ActionDispatch::Plugin,
        });
        Ok(())
    }

    pub fn dispatch_command_line(&mut self, command_line: impl Into<String>) -> anyhow::Result<()> {
        let cmd = command_line.into();
        if let Some(inv) = self.action_registry.parse_command_line(&cmd)? {
            self.action_queue.push(inv);
        }
        Ok(())
    }

    pub fn push_mode<M: Mode>(&mut self, handle: WidgetHandle<M::Widget>) -> anyhow::Result<()> {
        self.window.push_mode::<M>(handle)
    }

    pub fn current_mode_for(
        &mut self,
        widget_id: crate::tui::widget::WidgetId,
    ) -> anyhow::Result<ModeId> {
        self.window
            .modes
            .current_for_widget(widget_id)
            .map(|m| m.id)
            .ok_or_else(|| anyhow::anyhow!("Widget {widget_id:?} has no active mode"))
    }

    /// Fires a new event that will be processed in the current event loop.
    pub fn fire<E: crate::event::KeydoEvent>(&mut self, payload: E::Payload)
    where
        E::Payload: Send + Sync + 'static,
    {
        self.events.fire::<E>(payload);
    }
}
