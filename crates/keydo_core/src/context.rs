use std::any::Any;
use std::any::TypeId;
use std::sync::Arc;

use ratatui::layout::Rect;
use url::Url;

use crate::action::ActionRegistry;
use crate::attachment::AttachmentActionResult;
use crate::attachment::AttachmentFlow;
use crate::attachment::AttachmentId;
use crate::buffer::core::Buffer;
use crate::buffer::core::BufferBuilderError;
use crate::buffer::events::OpenedBuffer;
use crate::buffer::store::BufferHandle;
use crate::buffer::store::BufferStore;
use crate::config::GlobalConfig;
use crate::dispatch::DispatchBus;
use crate::extensions::GlobalExtensions;
use crate::keymap::KeymapRegistry;
use crate::live_config::ConfigSnapshot;
use crate::live_config::LiveConfig;
use crate::position::Position;
use crate::position::pos_at_coords;
use crate::runtime::GlobalRuntime;
use crate::selection::Selection;
use crate::server::ServerSnapshot;
use crate::tui::widget::FloatPlacement;
use crate::tui::widget::Floatable;
use crate::tui::widget::Focusable;
use crate::tui::widget::Seat;
use crate::tui::widget::ViewEnv;
use crate::tui::widget::WidgetId;
use crate::tui::widget::document::decoration::GlobalDecorationRegistry;
use crate::tui::widget::document::gutter::GlobalGutterRegistry;
use crate::tui::widget::document::layout::GlobalLayoutRegistry;
use crate::watch::FileWatcher;
use crate::window::TakenWidget;
use crate::window::Window;
use crate::window::WindowContext;
use crate::window::WindowId;
use crate::window::WindowOp;
use crate::window::WindowView;
use crate::workspace::WorkspaceSnapshot;

/// Every window the runtime is holding, looked up by id.
pub trait WindowLookup {
    fn window(&self, window_id: WindowId) -> Option<&Window>;
}

/// What every handler gets: the runtime's global surface, and any window by id.
pub trait ExecutionContext {
    fn buffers(&self) -> &Arc<BufferStore>;

    /// The config and runtime as they were when this handler started.
    fn config_snapshot(&self) -> &ConfigSnapshot;

    /// The handle to clone for anything that reads the config or runtime after this handler.
    fn live_config(&self) -> &LiveConfig;

    fn config(&self) -> &Arc<GlobalConfig> {
        &self.config_snapshot().config
    }

    fn runtime(&self) -> &Arc<GlobalRuntime> {
        &self.config_snapshot().runtime
    }

    fn keymaps(&self) -> &Arc<KeymapRegistry>;
    fn server(&self) -> &ServerSnapshot;
    fn workspace(&self) -> &WorkspaceSnapshot<'_>;
    fn globals(&self) -> &GlobalExtensions;
    fn layouts(&self) -> &Arc<GlobalLayoutRegistry>;

    /// The seat of whatever is drawn in `area` of this handler's window.
    fn seat_in(&self, area: Rect) -> Option<Seat>;

    /// The seat of the docked or main widget `widget` in this handler's window, as the window
    /// stands. `None` for a floating widget, which has to be placed: see [`Self::place`].
    fn seat_of(&self, widget: WidgetId) -> Option<Seat>;

    /// The seat of the widget this handler runs for; see [`Self::seat_of`]. Inside
    /// [`Self::seated`], the seat given there.
    fn seat(&self) -> Option<Seat>;

    /// [`Self::seat`], or for a floating widget the seat `float` places itself in.
    fn seat_or_place(&self, float: &dyn Floatable) -> Option<Seat> {
        self.seat().or_else(|| self.seat_in(self.place(float)?.area()))
    }

    /// Runs `run` with [`Self::seat`] answering `seat`: how a widget runs one it draws inside
    /// itself.
    fn seated(&mut self, seat: Option<Seat>, run: &mut dyn FnMut(&mut dyn ExecutionContext));

    /// Where `float`, the floating widget this handler runs for, goes as the window stands.
    /// `None` when it is hidden.
    fn place(&self, float: &dyn Floatable) -> Option<FloatPlacement>;
    fn watcher(&self) -> &FileWatcher;

    /// The window this handler ran for, or `None` when it ran for no one window.
    fn current_window_id(&self) -> Option<WindowId>;

    /// Reads and writes any window the runtime is holding. `None` once it has closed.
    fn window(&mut self, window_id: WindowId) -> Option<WindowContext<'_>>;

    /// The window of [`Self::current_window_id`], ready to read and write.
    fn current_window(&mut self) -> Option<WindowContext<'_>> {
        let window_id = self.current_window_id()?;
        self.window(window_id)
    }

    /// Gets events onto the main loop.
    fn dispatch(&self) -> &DispatchBus;
    // TODO: Change to actions
    fn action_registry(&self) -> &ActionRegistry;
}

/// The runtime's long-lived global handles, grouped so they can be lent as a
/// single borrow.
pub struct RuntimeEnv {
    pub buffers: Arc<BufferStore>,
    pub live_config: LiveConfig,
    pub actions: Arc<ActionRegistry>,
    pub keymaps: Arc<KeymapRegistry>,
    pub gutters: Arc<GlobalGutterRegistry>,
    pub decorations: Arc<GlobalDecorationRegistry>,
    pub layouts: Arc<GlobalLayoutRegistry>,
    pub globals: GlobalExtensions,
    pub server_snapshot: ServerSnapshot,
    pub watcher: FileWatcher,
}

/// The concrete context the runtime constructs and hands to handlers.
pub struct ExecutionContextInner<'a> {
    env: &'a RuntimeEnv,
    configured: Arc<ConfigSnapshot>,
    dispatch: &'a DispatchBus,
    workspace_snapshot: &'a WorkspaceSnapshot<'a>,
    /// The window this handler ran for, or `None` when it ran for no one window.
    window: Option<&'a Window>,
    lookup: &'a dyn WindowLookup,
    /// The seat a widget gave the one it is running inside itself, while it runs it.
    nested_seat: Option<Option<Seat>>,
    /// Deferred-write queue. Handlers push [`WindowOp`]s here via `window()`;
    /// [`Self::into_ops`] hands them back to the caller to apply.
    pending: Vec<(WindowId, WindowOp)>,
}

impl<'a> ExecutionContextInner<'a> {
    /// A context for a handler that ran for no one window.
    pub fn new_windowless(
        env: &'a RuntimeEnv,
        dispatch: &'a DispatchBus,
        workspace_snapshot: &'a WorkspaceSnapshot<'a>,
        lookup: &'a dyn WindowLookup,
    ) -> Self {
        Self {
            env,
            configured: env.live_config.load(),
            dispatch,
            workspace_snapshot,
            window: None,
            lookup,
            nested_seat: None,
            pending: Vec::new(),
        }
    }

    /// Consumes the context and hands back its queued ops, releasing the `&Window` borrow so
    /// the caller can re-borrow `&mut Window` to apply them.
    pub fn into_ops(self) -> Vec<(WindowId, WindowOp)> {
        self.pending
    }
}

pub struct ExecutionContextFactory<'a> {
    env: &'a RuntimeEnv,
    dispatch: &'a DispatchBus,
    lookup: &'a dyn WindowLookup,
}

impl<'a> ExecutionContextFactory<'a> {
    pub fn new(
        env: &'a RuntimeEnv,
        dispatch: &'a DispatchBus,
        lookup: &'a dyn WindowLookup,
    ) -> Self {
        Self { env, dispatch, lookup }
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
            configured: self.env.live_config.load(),
            dispatch: self.dispatch,
            workspace_snapshot: workspace,
            window: Some(window),
            lookup: self.lookup,
            nested_seat: None,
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

    /// Runs `run` on the attachment `id` names and on its widget, taking it off when `run`
    /// detaches it. `None` when there is no such attachment of `attachment_type`.
    pub fn with_attachment(
        &self,
        window: &mut Window,
        id: AttachmentId,
        attachment_type: TypeId,
        workspace: &WorkspaceSnapshot<'_>,
        run: impl FnOnce(
            &mut dyn Any,
            &mut dyn Focusable,
            &mut ExecutionContextInner<'_>,
        ) -> AttachmentActionResult,
    ) -> Option<(AttachmentActionResult, Vec<(WindowId, WindowOp)>)> {
        let host = window.attachment_host(id, attachment_type)?;
        let mut state = window.take_attached_state(id)?;
        let dispatched =
            self.with_focus_widget(window, host.widget_id(), workspace, |widget, ctx| {
                run(state.as_any_mut(), widget, ctx)
            });
        let flow = match &dispatched {
            Some((Ok(flow), _)) => *flow,
            Some((Err(_), _)) | None => AttachmentFlow::Keep,
        };
        window.restore_attached_state(id, state, flow);
        dispatched
    }
}

impl ExecutionContext for ExecutionContextInner<'_> {
    fn current_window_id(&self) -> Option<WindowId> {
        self.window.map(|window| window.id)
    }

    fn window(&mut self, window_id: WindowId) -> Option<WindowContext<'_>> {
        // The handler's own window is held aside by the runner, so it is not in the lookup.
        let window = match self.window {
            Some(window) if window.id == window_id => Some(window),
            _ => self.lookup.window(window_id),
        };
        let view = WindowView::new(window?);
        Some(WindowContext::new(view, window_id, &mut self.pending))
    }

    fn buffers(&self) -> &Arc<BufferStore> {
        &self.env.buffers
    }

    fn config_snapshot(&self) -> &ConfigSnapshot {
        &self.configured
    }

    fn live_config(&self) -> &LiveConfig {
        &self.env.live_config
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

    fn seat_in(&self, area: Rect) -> Option<Seat> {
        Some(Seat {
            area,
            mode: self.window?.focused_widget().mode,
            config: Arc::clone(&self.configured.config),
            gutters: Arc::clone(&self.env.gutters),
        })
    }

    fn seat_of(&self, widget: WidgetId) -> Option<Seat> {
        self.seat_in(self.window?.area_of(widget)?)
    }

    fn seat(&self) -> Option<Seat> {
        match &self.nested_seat {
            Some(seat) => seat.clone(),
            None => self.seat_of(self.window?.in_flight()?),
        }
    }

    fn seated(&mut self, seat: Option<Seat>, run: &mut dyn FnMut(&mut dyn ExecutionContext)) {
        let outer = self.nested_seat.replace(seat);
        run(self);
        self.nested_seat = outer;
    }

    fn place(&self, float: &dyn Floatable) -> Option<FloatPlacement> {
        let env = ViewEnv {
            env: self.env,
            configured: Arc::clone(&self.configured),
            workspace: self.workspace_snapshot,
        };
        self.window?.place_in_flight(&env, float)
    }

    fn layouts(&self) -> &Arc<GlobalLayoutRegistry> {
        &self.env.layouts
    }

    fn watcher(&self) -> &FileWatcher {
        &self.env.watcher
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
    open_buffer_from_url_at(ctx, url, None, None)
}

/// Open a buffer at a specific (1-based) line / column. If `line` is `None` this behaves
/// identically to [`open_buffer_from_url`].
pub fn open_buffer_from_url_at<C: ExecutionContext + ?Sized>(
    ctx: &mut C,
    url: Url,
    line: Option<usize>,
    column: Option<usize>,
) -> Result<BufferHandle, BufferBuilderError> {
    let handle = match already_open(ctx, &url) {
        Some(handle) => handle,
        None => {
            let buffer = Buffer::builder()
                .with_loader(ctx.runtime().syntax_loader())
                .from_url(url)?
                .build()?;
            let handle = ctx.buffers().insert(buffer);
            ctx.dispatch().dispatch_event::<OpenedBuffer>(handle.id());
            handle
        }
    };
    let selection = line.map(|line| {
        let buffer_arc = ctx.buffers().get_from_handle(&handle);
        let guard = buffer_arc.read();
        let row = line.saturating_sub(1);
        let col = column.unwrap_or(1).saturating_sub(1);
        Selection::point(pos_at_coords(guard.rope.slice(..), Position::new(row, col), true))
    });
    match (ctx.current_window(), selection) {
        (Some(mut window), Some(selection)) => {
            window.set_active_buffer_with_selection(handle.clone(), selection);
        }
        (Some(mut window), None) => window.set_active_buffer(handle.clone()),
        (None, _) => tracing::debug!(buffer_id = handle.id(), "buffer not made active: no window"),
    }
    Ok(handle)
}

/// A new handle on the buffer holding the file `url` names, when one is open.
fn already_open<C: ExecutionContext + ?Sized>(ctx: &mut C, url: &Url) -> Option<BufferHandle> {
    let path = url.to_file_path().ok()?;
    let held = *ctx.buffers().holding_file(&path).first()?;
    ctx.buffers().lease(held)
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
        match ctx.current_window() {
            Some(mut window) => window.set_active_buffer(buffer_handle.clone()),
            None => tracing::debug!(buffer_id, "buffer not made active: no window"),
        }
    }
    Ok(buffer_handle)
}
