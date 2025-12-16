use crate::action::ActionRegistry;
use crate::buffer::BufferMap;
use crate::event::EventContext;
use crate::event::KeydoEvent;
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
    pub(crate) window: &'a mut Window,
    pub actions: &'a ActionRegistry,
}

impl<'a> PluginExecutionContext<'a> {
    pub fn new(
        window: &'a mut Window,
        buffers: &'a mut BufferMap,
        settings: &'a GlobalSettings,
        events: &'a mut EventContext,
        actions: &'a ActionRegistry,
    ) -> Self {
        Self { buffers, settings, events, window, actions }
    }

    pub fn window(&mut self) -> ImmediateWindowOps<'_> {
        ImmediateWindowOps::new(self.window, self.buffers, self.settings, self.events)
    }

    pub fn invoke<A: crate::action::KeydoAction<Params = ()>>(&mut self)
    where
        A::Target: Send + Sync + 'static,
    {
        self.events.fire::<crate::action::InvokeAction>(crate::keymap::ActionInvocation {
            action: crate::action::ActionId::new(A::ID),
            params: ParamsSource::Unit,
        });
    }

    pub fn invoke_with<A: crate::action::KeydoAction>(&mut self, params: A::Params)
    where
        A::Params: Send + Sync + 'static,
    {
        self.events.fire::<crate::action::InvokeAction>(crate::keymap::ActionInvocation {
            action: crate::action::ActionId::new(A::ID),
            params: ParamsSource::Static(std::sync::Arc::new(params)),
        });
    }

    pub fn invoke_by_name(&mut self, action_id: impl Into<String>) {
        self.events.fire::<crate::action::InvokeActionByName>(action_id.into());
    }

    pub fn invoke_command_line(&mut self, command_line: impl Into<String>) {
        self.events.fire::<crate::action::InvokeCommandLine>(command_line.into());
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
    pub fn fire<E: KeydoEvent>(&mut self, payload: E::Payload)
    where
        E::Payload: Send + Sync + 'static,
    {
        self.events.fire::<E>(payload);
    }
}
