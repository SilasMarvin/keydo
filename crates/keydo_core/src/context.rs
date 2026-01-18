use std::sync::Arc;

use parking_lot::RwLock;
use snafu::Snafu;
use url::Url;

use crate::action::ActionRegistry;
use crate::action::ActionRequest;
use crate::action::ActionRequestError;
use crate::buffer::Buffer;
use crate::buffer::BufferBuilderError;
use crate::buffer::OpenedBuffer;
use crate::dispatch::DispatchBus;
use crate::event::KeydoEvent;
use crate::notification::Notification;
use crate::notification::UserNotification;
use crate::runtime::GlobalRuntime;
use crate::server::ServerId;
use crate::server::ServerSnapshot;
use crate::settings::GlobalSettings;
use crate::window::WindowId;
use crate::window::WindowOps;
use crate::window::WindowSnapshot;

#[derive(Debug, Snafu)]
pub enum ContextError {
    #[snafu(transparent)]
    ActionRequest { source: ActionRequestError },
}

/// Common runtime surface for all execution contexts (plugin, widget input, keybind).
pub trait ExecutionContext {
    /// Immediate or staged window ops, depending on the caller.
    type Ops<'a>: WindowOps
    where
        Self: 'a;

    fn buffers_mut(&mut self) -> &mut crate::buffer::BufferMap;
    fn settings(&self) -> &GlobalSettings;
    fn runtime(&self) -> &GlobalRuntime;
    fn window(&self) -> &WindowSnapshot;
    fn server(&self) -> &ServerSnapshot;
    fn server_id(&self) -> ServerId {
        self.server().id
    }
    fn origin_window_id(&self) -> WindowId {
        self.window().origin_window_id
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

    fn notify(&mut self, notification: Notification) {
        self.dispatch_event::<UserNotification>(notification);
    }

    // ---- Actions ----
    fn dispatch_action(&mut self, request: ActionRequest) -> Result<(), ContextError> {
        let Some(invocation) = request.resolve(self.action_registry())? else {
            return Ok(());
        };
        self.dispatch_bus().dispatch_action(invocation);
        Ok(())
    }

    fn dispatch_action_to_window(
        &mut self,
        window_id: crate::window::WindowId,
        request: ActionRequest,
    ) -> Result<(), ContextError> {
        let Some(invocation) = request.resolve(self.action_registry())? else {
            return Ok(());
        };
        self.dispatch_bus().dispatch_action_to(window_id, invocation);
        Ok(())
    }

    fn dispatch_action_to_origin(&mut self, request: ActionRequest) -> Result<(), ContextError> {
        self.dispatch_action_to_window(self.origin_window_id(), request)
    }

    fn open_buffer_from_url(
        &mut self,
        url: Url,
    ) -> Result<crate::buffer::BufferId, BufferBuilderError> {
        let buffer = Buffer::builder(url).with_loader(self.runtime().syntax_loader()).build()?;
        let buffer_id = buffer.id;
        let buffer_arc = Arc::new(RwLock::new(buffer));
        self.buffers_mut().insert(buffer_id, Arc::clone(&buffer_arc));
        self.dispatch_event::<OpenedBuffer>(buffer_id);
        self.window_ops().set_active_buffer(buffer_id);
        Ok(buffer_id)
    }
}
