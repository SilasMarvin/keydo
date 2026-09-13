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
use crate::dispatch::WindowDispatch;
use crate::extensions::GlobalExtensions;
use crate::keymap::KeymapRegistry;
use crate::keymap::PendingKeysSnapshot;
use crate::position::Position;
use crate::position::pos_at_coords;
use crate::runtime::GlobalRuntime;
use crate::selection::Selection;
use crate::server::ServerSnapshot;
use crate::tui::widget::Focusable;
use crate::tui::widget::WidgetId;
use crate::tui::widget::document::decoration::GlobalDecorationRegistry;
use crate::tui::widget::document::gutter::GlobalGutterRegistry;
use crate::window::TakenWidget;
use crate::window::Window;
use crate::window::WindowCommandError;
use crate::window::WindowContext;
use crate::window::WindowOp;
use crate::window::WindowView;
use crate::workspace::WorkspaceSnapshot;

/// Everything the editor holds that is true regardless of where anyone is looking.
///
/// Buffers, config, the runtime, the workspace: none of it belongs to a window, and all of it
/// is reachable without one. Handlers for events that are not about a window get this and only
/// this, so there is no window for them to read by accident.
pub trait KeydoContext {
    fn buffers(&self) -> &Arc<BufferStore>;
    fn config(&self) -> &Arc<GlobalConfig>;
    fn runtime(&self) -> &Arc<GlobalRuntime>;
    fn keymaps(&self) -> &Arc<KeymapRegistry>;
    fn server(&self) -> &ServerSnapshot;
    fn workspace(&self) -> &WorkspaceSnapshot<'_>;
    fn globals(&self) -> &GlobalExtensions;
    /// Gets events onto the main loop. Safe to keep: there is no window in it to go stale.
    fn dispatch(&self) -> &DispatchBus;
    // TODO: Change to actions
    fn action_registry(&self) -> &ActionRegistry;
}

/// A [`KeydoContext`] running inside a window, which actions and window events get.
pub trait ExecutionContext: KeydoContext {
    fn window(&mut self) -> WindowContext<'_>;
    /// Speaks for this window. Anything sent through it is dropped once the window closes, so
    /// do not store it past the handler — keep [`KeydoContext::dispatch`] instead.
    fn window_dispatch(&self) -> &WindowDispatch;
}

/// The runtime's long-lived global handles, grouped so they can be lent as a
/// single borrow.
pub struct RuntimeEnv {
    pub buffers: Arc<BufferStore>,
    pub config: Arc<GlobalConfig>,
    pub runtime: Arc<GlobalRuntime>,
    pub actions: Arc<ActionRegistry>,
    pub keymaps: Arc<KeymapRegistry>,
    pub gutters: Arc<GlobalGutterRegistry>,
    pub decorations: Arc<GlobalDecorationRegistry>,
    pub globals: GlobalExtensions,
    pub server_snapshot: ServerSnapshot,
}

/// The concrete context the runtime constructs and hands to handlers.
pub struct ExecutionContextInner<'a> {
    env: &'a RuntimeEnv,
    dispatch: &'a WindowDispatch,
    workspace_snapshot: &'a WorkspaceSnapshot<'a>,
    /// The frame's pending-key snapshot — runtime input, not window state, so it
    /// is carried alongside rather than read off `window`.
    pending_keys: &'a PendingKeysSnapshot,
    /// Live window borrow powering the `window()` reads. Contexts built for a
    /// widget have that widget detached, so those reads never alias its `&mut`.
    window: &'a Window,
    /// Deferred-write queue. Handlers push [`WindowOp`]s here via `window()`;
    /// [`Self::into_ops`] hands them back to the caller to apply.
    pending: Vec<WindowOp>,
}

impl ExecutionContextInner<'_> {
    /// Consume the context and return its queued ops, releasing the `&Window`
    /// borrow so the caller can re-borrow `&mut Window` to apply them via
    /// [`Window::apply_window_ops`].
    fn into_ops(self) -> Vec<WindowOp> {
        self.pending
    }
}

pub struct ExecutionContextFactory<'a> {
    env: &'a RuntimeEnv,
    dispatch: &'a WindowDispatch,
    pending_keys: PendingKeysSnapshot,
}

impl<'a> ExecutionContextFactory<'a> {
    pub fn new(
        env: &'a RuntimeEnv,
        dispatch: &'a WindowDispatch,
        pending_keys: PendingKeysSnapshot,
    ) -> Self {
        Self { env, dispatch, pending_keys }
    }

    fn build<'w>(
        &'w self,
        window: &'w Window,
        workspace: &'w WorkspaceSnapshot<'w>,
    ) -> ExecutionContextInner<'w>
    where
        'a: 'w,
    {
        ExecutionContextInner {
            env: self.env,
            dispatch: self.dispatch,
            workspace_snapshot: workspace,
            pending_keys: &self.pending_keys,
            window,
            pending: Vec::new(),
        }
    }

    /// Run `run` against the whole window — nothing detached — returning its
    /// result and the ops it queued.
    ///
    /// Ops are returned rather than applied so a caller running several handlers
    /// can apply once at the end, and so each caller decides whether a failing
    /// handler's ops still apply.
    pub fn with_window<R>(
        &self,
        window: &mut Window,
        workspace: &WorkspaceSnapshot<'_>,
        run: impl FnOnce(&mut ExecutionContextInner<'_>) -> R,
    ) -> (R, Vec<WindowOp>) {
        let mut ctx = self.build(window, workspace);
        let result = run(&mut ctx);
        (result, ctx.into_ops())
    }

    pub(crate) fn with_widget<R>(
        &self,
        window: &mut Window,
        widget_id: WidgetId,
        workspace: &WorkspaceSnapshot<'_>,
        run: impl FnOnce(&mut TakenWidget, &mut ExecutionContextInner<'_>) -> R,
    ) -> Option<(R, Vec<WindowOp>)> {
        window.with_detached(widget_id, |taken, window| {
            let mut ctx = self.build(window, workspace);
            let result = run(taken, &mut ctx);
            (result, ctx.into_ops())
        })
    }

    pub fn with_focus_widget<R>(
        &self,
        window: &mut Window,
        widget_id: WidgetId,
        workspace: &WorkspaceSnapshot<'_>,
        run: impl FnOnce(&mut dyn Focusable, &mut ExecutionContextInner<'_>) -> R,
    ) -> Option<(R, Vec<WindowOp>)> {
        let (result, ops) = self.with_widget(window, widget_id, workspace, |taken, ctx| {
            taken.as_focus_mut().map(|widget| run(widget, ctx))
        })?;
        // `ops` is empty on the render-only path: `run` never ran.
        Some((result?, ops))
    }

    pub fn apply(&self, window: &mut Window, ops: Vec<WindowOp>) -> Result<(), WindowCommandError> {
        window.apply_window_ops(ops, &self.env.buffers, &self.env.config, self.dispatch)
    }
}

impl KeydoContext for ExecutionContextInner<'_> {
    fn buffers(&self) -> &Arc<BufferStore> {
        &self.env.buffers
    }

    fn config(&self) -> &Arc<GlobalConfig> {
        &self.env.config
    }

    fn runtime(&self) -> &Arc<GlobalRuntime> {
        &self.env.runtime
    }

    fn keymaps(&self) -> &Arc<KeymapRegistry> {
        &self.env.keymaps
    }

    fn server(&self) -> &ServerSnapshot {
        &self.env.server_snapshot
    }

    fn workspace(&self) -> &WorkspaceSnapshot<'_> {
        self.workspace_snapshot
    }

    fn globals(&self) -> &GlobalExtensions {
        &self.env.globals
    }

    fn dispatch(&self) -> &DispatchBus {
        self.dispatch.bus()
    }

    fn action_registry(&self) -> &ActionRegistry {
        &self.env.actions
    }
}

impl ExecutionContext for ExecutionContextInner<'_> {
    fn window(&mut self) -> WindowContext<'_> {
        let view = WindowView::new(self.window, self.pending_keys);
        WindowContext::new(view, &mut self.pending)
    }

    fn window_dispatch(&self) -> &WindowDispatch {
        self.dispatch
    }
}

/// The context for an event that is not about any window.
///
/// There is no window field, which is the whole point: a handler here cannot read one, so it
/// cannot read the wrong one. `workspace` is rooted at the editor's working directory rather
/// than at whatever buffer some window happens to be showing.
pub struct GlobalContextInner<'a> {
    env: &'a RuntimeEnv,
    dispatch: &'a DispatchBus,
    workspace_snapshot: &'a WorkspaceSnapshot<'a>,
}

impl<'a> GlobalContextInner<'a> {
    pub fn new(
        env: &'a RuntimeEnv,
        dispatch: &'a DispatchBus,
        workspace_snapshot: &'a WorkspaceSnapshot<'a>,
    ) -> Self {
        Self { env, dispatch, workspace_snapshot }
    }
}

impl KeydoContext for GlobalContextInner<'_> {
    fn buffers(&self) -> &Arc<BufferStore> {
        &self.env.buffers
    }

    fn config(&self) -> &Arc<GlobalConfig> {
        &self.env.config
    }

    fn runtime(&self) -> &Arc<GlobalRuntime> {
        &self.env.runtime
    }

    fn keymaps(&self) -> &Arc<KeymapRegistry> {
        &self.env.keymaps
    }

    fn server(&self) -> &ServerSnapshot {
        &self.env.server_snapshot
    }

    fn workspace(&self) -> &WorkspaceSnapshot<'_> {
        self.workspace_snapshot
    }

    fn globals(&self) -> &GlobalExtensions {
        &self.env.globals
    }

    fn dispatch(&self) -> &DispatchBus {
        self.dispatch
    }

    fn action_registry(&self) -> &ActionRegistry {
        &self.env.actions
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
