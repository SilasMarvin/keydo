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
use crate::keymap::PendingKeysSnapshot;
use crate::position::Position;
use crate::position::pos_at_coords;
use crate::runtime::GlobalRuntime;
use crate::selection::Selection;
use crate::server::ServerSnapshot;
use crate::tui::widget::Focusable;
use crate::tui::widget::WidgetId;
use crate::window::TakenWidget;
use crate::window::Window;
use crate::window::WindowCommandError;
use crate::window::WindowContext;
use crate::window::WindowOp;
use crate::window::WindowView;
use crate::workspace::WorkspaceSnapshot;

/// Common runtime surface for all execution contexts (plugin, widget input, keybind).
pub trait ExecutionContext {
    fn buffers(&self) -> &Arc<BufferStore>;
    fn config(&self) -> &Arc<GlobalConfig>;
    fn runtime(&self) -> &Arc<GlobalRuntime>;
    fn keymaps(&self) -> &Arc<KeymapRegistry>;
    fn server(&self) -> &ServerSnapshot;
    fn workspace(&self) -> &WorkspaceSnapshot<'_>;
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
    /// The frame's pending-key snapshot — runtime input, not window state, so it
    /// is carried alongside rather than read off `window`.
    pending_keys: PendingKeysSnapshot,
    /// Deferred-write queue. Handlers push [`WindowOp`]s here via `window()`;
    /// [`Self::into_ops`] hands them back to the caller to apply.
    pending: Vec<WindowOp>,
    /// Live window borrow powering the `window()` reads. The widget currently
    /// executing is detached from it, so those reads never alias the `&mut`
    /// widget. Released when the context is consumed by
    /// [`Self::into_ops`], which is what lets the caller re-borrow `&mut Window`
    /// to apply the queued ops.
    window: &'a Window,
}

impl<'a> ExecutionContextInner<'a> {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        window: &'a Window,
        pending_keys: PendingKeysSnapshot,
        buffers: Arc<BufferStore>,
        config: Arc<GlobalConfig>,
        runtime: Arc<GlobalRuntime>,
        dispatch: DispatchBus,
        action_registry: &'a ActionRegistry,
        server_snapshot: ServerSnapshot,
        workspace_snapshot: WorkspaceSnapshot<'a>,
        keymaps: Arc<KeymapRegistry>,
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
            pending_keys,
            pending: Vec::new(),
            window,
        }
    }

    /// Consume the context and return its queued ops, releasing the `&Window`
    /// borrow so the caller can re-borrow `&mut Window` to apply them via
    /// [`Window::apply_window_ops`].
    pub fn into_ops(self) -> Vec<WindowOp> {
        self.pending
    }
}

/// Bundles the per-dispatch-invariant handles needed to build an
/// [`ExecutionContextInner`], so callers don't respell ten arguments at every
/// widget/plugin/keybind entry point.
///
/// Holds borrows only, and — crucially — borrows none of the `Window` store, so
/// it coexists with the `&mut Window` a detached-widget dispatch holds. Build it
/// once per dispatch, then call [`Self::build`] for each handler.
pub struct ExecutionContextFactory<'a> {
    buffers: &'a Arc<BufferStore>,
    config: &'a Arc<GlobalConfig>,
    runtime: &'a Arc<GlobalRuntime>,
    dispatch: &'a DispatchBus,
    actions: &'a ActionRegistry,
    server_snapshot: &'a ServerSnapshot,
    keymaps: &'a Arc<KeymapRegistry>,
    /// Runtime input shared by every context this factory builds for the
    /// dispatch. Cloned into each [`ExecutionContextInner`].
    pending_keys: PendingKeysSnapshot,
}

impl<'a> ExecutionContextFactory<'a> {
    /// Bundle the per-dispatch handles. Each is taken *by reference* so the
    /// borrows stay disjoint at the call site: passing `&runner.buffers`,
    /// `&runner.config`, … borrows those fields individually and leaves
    /// `runner.windows` free for the `&mut` every dispatch path needs. A
    /// `&self`-style helper on the runner can't do this — it would borrow all of
    /// the runner and collide with that `&mut Window`.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        buffers: &'a Arc<BufferStore>,
        config: &'a Arc<GlobalConfig>,
        runtime: &'a Arc<GlobalRuntime>,
        dispatch: &'a DispatchBus,
        actions: &'a ActionRegistry,
        server_snapshot: &'a ServerSnapshot,
        keymaps: &'a Arc<KeymapRegistry>,
        pending_keys: PendingKeysSnapshot,
    ) -> Self {
        Self { buffers, config, runtime, dispatch, actions, server_snapshot, keymaps, pending_keys }
    }

    /// Build a context reading `window` live. Any widget detached for the current
    /// handler is covered by `Window`'s own detach record, so nothing extra is
    /// threaded through here.
    pub fn build<'w>(
        &self,
        window: &'w Window,
        workspace: WorkspaceSnapshot<'w>,
    ) -> ExecutionContextInner<'w>
    where
        'a: 'w,
    {
        ExecutionContextInner::new(
            window,
            self.pending_keys.clone(),
            Arc::clone(self.buffers),
            Arc::clone(self.config),
            Arc::clone(self.runtime),
            self.dispatch.clone(),
            self.actions,
            self.server_snapshot.clone(),
            workspace,
            Arc::clone(self.keymaps),
        )
    }

    /// Detach `widget_id`, run `run` against it with a context reading the window
    /// live (with that widget absent, so the context's window reads can't alias
    /// the `&mut`), then restore it. Returns `run`'s result plus
    /// the ops it queued, or `None` if the widget isn't present.
    ///
    /// This is the only take/restore pair outside the render path, so no dispatch
    /// can leak a detached widget. (A panic inside `run` still would — handler
    /// panics are already fatal to the editor, so there is no unwind guard.)
    ///
    /// Ops are handed back rather than applied so callers can batch several
    /// handlers and apply once, keeping the window update atomic. Apply them with
    /// [`Self::apply`].
    pub(crate) fn with_widget<R>(
        &self,
        window: &mut Window,
        widget_id: WidgetId,
        workspace: WorkspaceSnapshot<'_>,
        run: impl FnOnce(&mut TakenWidget, &mut ExecutionContextInner<'_>) -> R,
    ) -> Option<(R, Vec<WindowOp>)> {
        let mut taken = window.take_widget(widget_id)?;
        let (result, ops) = {
            let mut ctx = self.build(&*window, workspace);
            let result = run(&mut taken, &mut ctx);
            (result, ctx.into_ops())
        };
        window.restore_widget(taken);
        Some((result, ops))
    }

    /// As [`Self::with_widget`], but hands `run` the widget as `&mut dyn
    /// Focusable`. Returns `None` for a missing *or* render-only widget, so
    /// callers get one "no focusable target" answer instead of nested options.
    pub fn with_focus_widget<R>(
        &self,
        window: &mut Window,
        widget_id: WidgetId,
        workspace: WorkspaceSnapshot<'_>,
        run: impl FnOnce(&mut dyn Focusable, &mut ExecutionContextInner<'_>) -> R,
    ) -> Option<(R, Vec<WindowOp>)> {
        let (result, ops) = self.with_widget(window, widget_id, workspace, |taken, ctx| {
            taken.as_focus_mut().map(|widget| run(widget, ctx))
        })?;
        // Dropping `ops` on the render-only path is safe: `run` never ran, so
        // nothing was queued.
        Some((result?, ops))
    }

    /// Apply ops queued on a context this factory built, using the handles it
    /// already holds.
    pub fn apply(&self, window: &mut Window, ops: Vec<WindowOp>) -> Result<(), WindowCommandError> {
        window.apply_window_ops(ops, self.buffers, self.config, self.dispatch)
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

    fn window(&mut self) -> WindowContext<'_> {
        let view = WindowView::new(self.window, &self.pending_keys);
        WindowContext::new(view, &mut self.pending)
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
