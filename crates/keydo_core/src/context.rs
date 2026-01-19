use std::sync::Arc;

use parking_lot::RwLock;
use url::Url;

use crate::action::ActionRegistry;
use crate::buffer::Buffer;
use crate::buffer::BufferBuilderError;
use crate::buffer::OpenedBuffer;
use crate::dispatch::DispatchBus;
use crate::keymap::KeymapRegistry;
use crate::runtime::GlobalRuntime;
use crate::server::ServerId;
use crate::server::ServerSnapshot;
use crate::settings::GlobalSettings;
use crate::window::WindowId;
use crate::window::WindowOps;
use crate::window::WindowSnapshot;
use crate::workspace::WorkspaceSnapshot;

/// Common runtime surface for all execution contexts (plugin, widget input, keybind).
pub trait ExecutionContext {
    /// Immediate or staged window ops, depending on the caller.
    type Ops<'a>: WindowOps
    where
        Self: 'a;

    fn buffers(&self) -> &crate::buffer::BufferMap;
    fn buffers_mut(&mut self) -> &mut crate::buffer::BufferMap;
    fn settings(&self) -> &Arc<GlobalSettings>;
    fn runtime(&self) -> &Arc<GlobalRuntime>;
    fn keymaps(&self) -> &Arc<KeymapRegistry>;
    fn window(&self) -> &WindowSnapshot;
    fn server(&self) -> &ServerSnapshot;
    fn workspace(&self) -> &WorkspaceSnapshot<'_>;
    fn server_id(&self) -> ServerId {
        self.server().id
    }
    fn origin_window_id(&self) -> WindowId {
        self.window().origin.window_id
    }
    fn refresh_snapshot(&mut self);
    fn window_ops(&mut self) -> Self::Ops<'_>;
    fn dispatch(&self) -> &DispatchBus;
    fn action_registry(&self) -> &ActionRegistry;
}

pub fn open_buffer_from_url<C: ExecutionContext>(
    ctx: &mut C,
    url: Url,
) -> Result<crate::buffer::BufferId, BufferBuilderError> {
    let buffer = Buffer::builder(url).with_loader(ctx.runtime().syntax_loader()).build()?;
    let buffer_id = buffer.id;
    let buffer_arc = Arc::new(RwLock::new(buffer));
    ctx.buffers_mut().insert(buffer_id, Arc::clone(&buffer_arc));
    ctx.dispatch().dispatch_event::<OpenedBuffer>(buffer_id);
    ctx.window_ops().set_active_buffer(buffer_id);
    Ok(buffer_id)
}
