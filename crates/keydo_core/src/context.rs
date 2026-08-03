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
use crate::extensions::GlobalExtensions;
use crate::keymap::KeymapRegistry;
use crate::position::Position;
use crate::position::pos_at_coords;
use crate::runtime::GlobalRuntime;
use crate::selection::Selection;
use crate::server::ServerSnapshot;
use crate::window::Window;
use crate::window::WindowCommandError;
use crate::window::WindowContext;
use crate::window::WindowState;
use crate::workspace::WorkspaceSnapshot;

/// Common runtime surface for all execution contexts (plugin, widget input, keybind).
pub trait ExecutionContext {
    fn buffers(&self) -> &Arc<BufferStore>;
    fn config(&self) -> &Arc<GlobalConfig>;
    fn runtime(&self) -> &Arc<GlobalRuntime>;
    fn keymaps(&self) -> &Arc<KeymapRegistry>;
    fn server(&self) -> &ServerSnapshot;
    fn workspace(&self) -> &WorkspaceSnapshot<'_>;
    fn globals(&self) -> &GlobalExtensions;
    fn window(&mut self) -> WindowContext<'_>;
    fn dispatch(&self) -> &DispatchBus;
    // TODO: Change to actions
    fn action_registry(&self) -> &ActionRegistry;
}

/// The concrete context the runtime constructs and hands to handlers
pub struct ExecutionContextInner<'a> {
    buffers: Arc<BufferStore>,
    config: Arc<GlobalConfig>,
    runtime: Arc<GlobalRuntime>,
    dispatch: DispatchBus,
    action_registry: &'a ActionRegistry,
    server_snapshot: ServerSnapshot,
    workspace_snapshot: WorkspaceSnapshot<'a>,
    keymaps: Arc<KeymapRegistry>,
    globals: GlobalExtensions,
    state: WindowState,
}

impl<'a> ExecutionContextInner<'a> {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        state: WindowState,
        buffers: Arc<BufferStore>,
        config: Arc<GlobalConfig>,
        runtime: Arc<GlobalRuntime>,
        dispatch: DispatchBus,
        action_registry: &'a ActionRegistry,
        server_snapshot: ServerSnapshot,
        workspace_snapshot: WorkspaceSnapshot<'a>,
        keymaps: Arc<KeymapRegistry>,
        globals: GlobalExtensions,
    ) -> Self {
        Self {
            buffers,
            config,
            runtime,
            dispatch,
            action_registry,
            server_snapshot,
            workspace_snapshot,
            keymaps,
            globals,
            state,
        }
    }

    /// Runtime-internal: drain queued ops into the runtime's `&mut Window`.
    pub fn drain(&mut self, window: &mut Window) -> Result<(), WindowCommandError> {
        let ops = std::mem::take(&mut self.state.pending);
        Window::apply_window_ops(window, ops, &self.buffers, &self.config, &self.dispatch)
    }
}

impl ExecutionContext for ExecutionContextInner<'_> {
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

    fn globals(&self) -> &GlobalExtensions {
        &self.globals
    }

    fn window(&mut self) -> WindowContext<'_> {
        WindowContext::new(&mut self.state)
    }

    fn dispatch(&self) -> &DispatchBus {
        &self.dispatch
    }

    fn action_registry(&self) -> &ActionRegistry {
        self.action_registry
    }
}

pub fn open_buffer_from_url<C: ExecutionContext + ?Sized>(
    ctx: &mut C,
    url: Url,
) -> Result<BufferHandle, BufferBuilderError> {
    let buffer =
        Buffer::builder().with_loader(ctx.runtime().syntax_loader()).from_url(url)?.build()?;
    insert_buffer(ctx, buffer, true)
}

/// Open a buffer at a specific (1-based) line / column. If `line` is `None` this behaves
/// identically to [`open_buffer_from_url`].
pub fn open_buffer_from_url_at<C: ExecutionContext + ?Sized>(
    ctx: &mut C,
    url: Url,
    line: Option<usize>,
    column: Option<usize>,
) -> Result<BufferHandle, BufferBuilderError> {
    let buffer =
        Buffer::builder().with_loader(ctx.runtime().syntax_loader()).from_url(url)?.build()?;
    let Some(line) = line else {
        return insert_buffer(ctx, buffer, true);
    };

    let handle = ctx.buffers().insert(buffer);
    ctx.dispatch().dispatch_event::<OpenedBuffer>(handle.id());

    let buffer_arc = ctx.buffers().get_from_handle(&handle);
    let char_idx = {
        let guard = buffer_arc.read();
        let row = line.saturating_sub(1);
        let col = column.unwrap_or(1).saturating_sub(1);
        pos_at_coords(guard.rope.slice(..), Position::new(row, col), true)
    };

    ctx.window().set_active_buffer_with_selection(handle.clone(), Selection::point(char_idx));
    Ok(handle)
}

pub fn open_buffer_from_text<C: ExecutionContext + ?Sized>(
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

pub fn insert_buffer<C: ExecutionContext + ?Sized>(
    ctx: &mut C,
    buffer: Buffer,
    set_active: bool,
) -> Result<BufferHandle, BufferBuilderError> {
    let buffer_handle = ctx.buffers().insert(buffer);
    let buffer_id = buffer_handle.id();
    ctx.dispatch().dispatch_event::<OpenedBuffer>(buffer_id);
    if set_active {
        ctx.window().set_active_buffer(buffer_handle.clone());
    }
    Ok(buffer_handle)
}
