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
use crate::window::WindowContext;
use crate::window::WindowId;
use crate::window::WindowOp;
use crate::window::WindowView;
use crate::workspace::WorkspaceSnapshot;

/// Every window the runtime is holding, so a context can reach one by id without naming the
/// runner's own map type, which lives in a crate `keydo_core` does not depend on.
pub trait WindowLookup {
    fn window(&self, window_id: WindowId) -> Option<&Window>;
}

/// What every handler gets: the runtime's global surface, and any window by id.
///
/// There is no windowless variant. A handler that ran for one window learns which from
/// [`window_id`](Self::window_id); one that ran for none gets `None` there and can still reach
/// any window whose id it knows.
pub trait ExecutionContext {
    fn buffers(&self) -> &Arc<BufferStore>;
    fn config(&self) -> &Arc<GlobalConfig>;
    fn runtime(&self) -> &Arc<GlobalRuntime>;
    fn keymaps(&self) -> &Arc<KeymapRegistry>;
    fn server(&self) -> &ServerSnapshot;
    fn workspace(&self) -> &WorkspaceSnapshot<'_>;
    fn globals(&self) -> &GlobalExtensions;

    /// The window this handler ran for, or `None` when it ran for no one window.
    fn window_id(&self) -> Option<WindowId>;

    /// Reads and writes any window the runtime is holding. `None` once it has closed.
    /// Writes are queued and applied after the handler returns, like every window write.
    fn window(&mut self, window_id: WindowId) -> Option<WindowContext<'_>>;

    /// The window this handler ran for. `None` when it ran for none, or when that window has
    /// closed since.
    fn current_window(&mut self) -> Option<WindowContext<'_>> {
        let window_id = self.window_id()?;
        self.window(window_id)
    }

    /// Gets events onto the main loop. Names no window, so a plugin can hold onto it.
    fn dispatch(&self) -> &DispatchBus;
    // TODO: Change to actions
    fn action_registry(&self) -> &ActionRegistry;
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
    /// Every window, for `window_by_id`.
    lookup: &'a dyn WindowLookup,
    /// Deferred-write queue. Handlers push [`WindowOp`]s here via `window()`;
    /// [`Self::into_ops`] hands them back to the caller to apply.
    pending: Vec<(WindowId, WindowOp)>,
}

impl ExecutionContextInner<'_> {
    /// Consume the context and return its queued ops, releasing the `&Window`
    /// borrow so the caller can re-borrow `&mut Window` to apply them via
    /// [`Window::apply_window_ops`].
    fn into_ops(self) -> Vec<(WindowId, WindowOp)> {
        self.pending
    }
}

pub struct ExecutionContextFactory<'a> {
    env: &'a RuntimeEnv,
    dispatch: &'a WindowDispatch,
    pending_keys: PendingKeysSnapshot,
    lookup: &'a dyn WindowLookup,
}

impl<'a> ExecutionContextFactory<'a> {
    pub fn new(
        env: &'a RuntimeEnv,
        dispatch: &'a WindowDispatch,
        pending_keys: PendingKeysSnapshot,
        lookup: &'a dyn WindowLookup,
    ) -> Self {
        Self { env, dispatch, pending_keys, lookup }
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
            lookup: self.lookup,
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
        window: &Window,
        workspace: &WorkspaceSnapshot<'_>,
        run: impl FnOnce(&mut ExecutionContextInner<'_>) -> R,
    ) -> (R, Vec<(WindowId, WindowOp)>) {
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
    ) -> Option<(R, Vec<(WindowId, WindowOp)>)> {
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
    ) -> Option<(R, Vec<(WindowId, WindowOp)>)> {
        let (result, ops) = self.with_widget(window, widget_id, workspace, |taken, ctx| {
            taken.as_focus_mut().map(|widget| run(widget, ctx))
        })?;
        // `ops` is empty on the render-only path: `run` never ran.
        Some((result?, ops))
    }
}

impl ExecutionContext for ExecutionContextInner<'_> {
    fn window_id(&self) -> Option<WindowId> {
        Some(self.window.id)
    }

    fn window(&mut self, window_id: WindowId) -> Option<WindowContext<'_>> {
        // This handler's own window is held aside by the runner while a widget of it is
        // detached, so it is not in the lookup. Answer it from the borrow we already have.
        let window = if window_id == self.window.id {
            Some(self.window)
        } else {
            self.lookup.window(window_id)
        };
        let view = WindowView::new(window?, self.pending_keys);
        Some(WindowContext::new(view, window_id, &mut self.pending))
    }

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

/// The context for an event that is not about any window. Its workspace snapshot is rooted at
/// the editor's working directory.
pub struct KeydoContextInner<'a> {
    env: &'a RuntimeEnv,
    dispatch: &'a DispatchBus,
    workspace_snapshot: &'a WorkspaceSnapshot<'a>,
    lookup: &'a dyn WindowLookup,
    /// No keys are part-way through a chord when an event arrives that named no window.
    pending_keys: PendingKeysSnapshot,
    /// Writes this handler queued against named windows, drained by the runtime after it
    /// returns — the same deferral a windowed handler has always had.
    pending: Vec<(WindowId, WindowOp)>,
}

impl<'a> KeydoContextInner<'a> {
    /// Consume the context and return the writes it queued, by window.
    pub fn into_ops(self) -> Vec<(WindowId, WindowOp)> {
        self.pending
    }

    pub fn new(
        env: &'a RuntimeEnv,
        dispatch: &'a DispatchBus,
        workspace_snapshot: &'a WorkspaceSnapshot<'a>,
        lookup: &'a dyn WindowLookup,
    ) -> Self {
        Self {
            env,
            dispatch,
            workspace_snapshot,
            lookup,
            pending_keys: PendingKeysSnapshot::default(),
            pending: Vec::new(),
        }
    }
}

impl ExecutionContext for KeydoContextInner<'_> {
    fn window_id(&self) -> Option<WindowId> {
        None
    }

    fn window(&mut self, window_id: WindowId) -> Option<WindowContext<'_>> {
        let view = WindowView::new(self.lookup.window(window_id)?, &self.pending_keys);
        Some(WindowContext::new(view, window_id, &mut self.pending))
    }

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

    if let Some(mut window) = ctx.current_window() {
        window.set_active_buffer_with_selection(handle.clone(), Selection::point(char_idx));
    }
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
    if set_active && let Some(mut window) = ctx.current_window() {
        window.set_active_buffer(buffer_handle.clone());
    }
    Ok(buffer_handle)
}
