use std::sync::Arc;

use ropey::Rope;
use url::Url;

use crate::action::ActionRegistry;
use crate::buffer::core::Buffer;
use crate::buffer::core::BufferBuilderError;
use crate::buffer::events::OpenedBuffer;
use crate::buffer::store::BufferHandle;
use crate::buffer::store::BufferStore;
use crate::config::GlobalConfig;
use crate::dispatch::DispatchBus;
use crate::keymap::KeymapRegistry;
use crate::runtime::GlobalRuntime;
use crate::server::ServerId;
use crate::server::ServerSnapshot;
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

    fn buffers(&self) -> &Arc<BufferStore>;
    fn config(&self) -> &Arc<GlobalConfig>;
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
) -> Result<BufferHandle, BufferBuilderError> {
    let buffer =
        Buffer::builder().with_loader(ctx.runtime().syntax_loader()).from_url(url)?.build()?;
    insert_buffer(ctx, buffer, true)
}

pub fn open_buffer_from_text<C: ExecutionContext>(
    ctx: &mut C,
    url: Url,
    text: &str,
) -> Result<BufferHandle, BufferBuilderError> {
    let rope = Rope::from_str(text);
    let buffer = Buffer::builder()
        .with_loader(ctx.runtime().syntax_loader())
        .from_rope(url.to_string(), rope)
        .build()?;
    insert_buffer(ctx, buffer, true)
}

pub fn insert_buffer<C: ExecutionContext>(
    ctx: &mut C,
    buffer: Buffer,
    set_active: bool,
) -> Result<BufferHandle, BufferBuilderError> {
    let buffer_handle = ctx.buffers().insert(buffer);
    let buffer_id = buffer_handle.id();
    ctx.dispatch().dispatch_event::<OpenedBuffer>(buffer_id);
    if set_active {
        ctx.window_ops().set_active_buffer(buffer_handle.clone());
    }
    Ok(buffer_handle)
}
