//! What a call reads and what it queues.
//!
//! Every call into a widget, plugin or part is handed one of two contexts, typed by who the call
//! is for:
//!
//! - [`Ctx`] is what a call reads: the runtime, and its window as the call began. It is `Copy`, and
//!   every read returns a borrow of the call's lifetime, so a read can be kept while the call
//!   queues writes. Draw calls get only this.
//! - [`CtxMut`] is what a call reads and queues. It derefs to [`Ctx`].
//!
//! The scope `S` is [`Global`] (no window), [`InWindow`] (one window) or [`Of<W>`] (one widget of
//! type `W`). Each scope has only its own methods, so asking for what a call does not have fails
//! to compile.
//!
//! Effects come in three classes, and each method says which it is:
//!
//! - Window ops are queued, and land in order after the call. A target gone by then is logged and
//!   skipped.
//! - Buffer-store writes and both extension bags land at once.
//! - Config, the active root, areas and mode are frozen as the call starts.
//!
//! A read of another window can show an edit that window's editors have not followed yet.

use std::convert::Infallible;
use std::marker::PhantomData;
use std::ops::Deref;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;

use parking_lot::RwLock;
use parking_lot::RwLockReadGuard;
use parking_lot::RwLockWriteGuard;
use ratatui::layout::Position;
use ratatui::layout::Rect;

use crate::action::ActionRegistry;
use crate::attachment::Attachment;
use crate::attachment::AttachmentHandle;
use crate::buffer::BufferId;
use crate::buffer::core::Buffer;
use crate::buffer::events::OpenedBuffer;
use crate::buffer::events::Retarget;
use crate::buffer::store::BufferHandle;
use crate::buffer::store::BufferReads;
use crate::buffer::store::BufferStore;
use crate::buffer::store::RemoveBufferError;
use crate::config::GlobalConfig;
use crate::dispatch::DispatchBus;
use crate::extensions::Extensions;
use crate::extensions::GlobalExtensions;
use crate::keymap::KeymapRegistry;
use crate::live_config::ConfigSnapshot;
use crate::live_config::LiveConfig;
use crate::mode::ModeId;
use crate::runtime::GlobalRuntime;
use crate::server::ServerSnapshot;
use crate::tui::widget::Focus;
use crate::tui::widget::Focusable;
use crate::tui::widget::Mount;
use crate::tui::widget::Placed;
use crate::tui::widget::RenderOnly;
use crate::tui::widget::Renderable;
use crate::tui::widget::WidgetId;
use crate::tui::widget::document::decoration::GlobalDecorationRegistry;
use crate::tui::widget::document::gutter::GlobalGutterRegistry;
use crate::tui::widget::document::layout::GlobalLayoutRegistry;
use crate::tui::widget::erased::Erased;
use crate::tui::widget::erased::ErasedFocus;
use crate::watch::FileWatcher;
use crate::window::ActiveHandle;
use crate::window::ActiveWidget;
use crate::window::FocusId;
use crate::window::Handle;
use crate::window::OriginContext;
use crate::window::PendingKeysSnapshot;
use crate::window::Window;
use crate::window::WindowId;
use crate::window::WindowOp;

mod buffers;
mod factory;
mod ops;

pub use buffers::already_open;
pub use buffers::open_buffer_from_url;
pub use buffers::open_buffer_from_url_at;
pub use factory::CtxFactory;
pub use factory::Queued;
pub use ops::On;
pub use ops::OnTarget;

// ===== scopes =====

mod scope {
    pub trait Sealed: Sized + 'static {
        /// The widget a context of this scope is for; `()` when it is for none.
        type Own: Copy + 'static;
    }
    pub trait WindowedSealed {}
    pub trait EventSealed: super::CtxScope {
        /// `ctx` as this scope's, when it is.
        fn narrow<'c, 'a>(ctx: super::EventCtx<'c, 'a>) -> Option<&'c mut super::CtxMut<'a, Self>>;
    }
}

/// The context an event's plugin handlers run with, for whichever scope the event has.
pub enum EventCtx<'c, 'a> {
    Global(&'c mut CtxMut<'a, Global>),
    InWindow(&'c mut CtxMut<'a, InWindow>),
}

impl<'a> EventCtx<'_, 'a> {
    /// The same context, for one more handler.
    pub fn reborrow(&mut self) -> EventCtx<'_, 'a> {
        match self {
            EventCtx::Global(ctx) => EventCtx::Global(ctx),
            EventCtx::InWindow(ctx) => EventCtx::InWindow(ctx),
        }
    }
}

/// Who a call is for: [`Global`], [`InWindow`] or [`Of`]. Sealed.
pub trait CtxScope: scope::Sealed {}
/// A scope with one window: [`InWindow`] and [`Of`].
pub trait Windowed: CtxScope + scope::WindowedSealed {}
/// What an event can be scoped to: [`Global`] or [`InWindow`].
pub trait EventScope: CtxScope + scope::EventSealed {}

pub(crate) use scope::EventSealed;

/// No window: windowless events and startup.
pub enum Global {}
/// One window: plugin actions, inline keybinds, window events, parts.
pub enum InWindow {}
/// One widget: its draw calls, settle, input, actions, claims, listeners and attachments on it.
pub struct Of<W>(Infallible, PhantomData<fn() -> W>);

impl scope::Sealed for Global {
    type Own = ();
}
impl scope::Sealed for InWindow {
    type Own = ();
}
impl<W: Renderable> scope::Sealed for Of<W> {
    type Own = Own<W::Mount>;
}
impl CtxScope for Global {}
impl CtxScope for InWindow {}
impl<W: Renderable> CtxScope for Of<W> {}
impl scope::WindowedSealed for InWindow {}
impl<W: Renderable> scope::WindowedSealed for Of<W> {}
impl Windowed for InWindow {}
impl<W: Renderable> Windowed for Of<W> {}
impl scope::EventSealed for Global {
    fn narrow<'c, 'a>(ctx: EventCtx<'c, 'a>) -> Option<&'c mut CtxMut<'a, Self>> {
        match ctx {
            EventCtx::Global(ctx) => Some(ctx),
            EventCtx::InWindow(_) => None,
        }
    }
}
impl scope::EventSealed for InWindow {
    fn narrow<'c, 'a>(ctx: EventCtx<'c, 'a>) -> Option<&'c mut CtxMut<'a, Self>> {
        match ctx {
            EventCtx::InWindow(ctx) => Some(ctx),
            EventCtx::Global(_) => None,
        }
    }
}
impl EventScope for Global {}
impl EventScope for InWindow {}

// ===== the runtime =====

/// Every window the runtime is holding, looked up by id.
pub trait WindowLookup {
    fn window(&self, window_id: WindowId) -> Option<&Window>;
}

/// The runtime's long-lived handles. Plugins never hold one; the runner and the test stage do.
pub struct RuntimeEnv {
    pub(crate) buffers: BufferReads,
    pub(crate) live_config: LiveConfig,
    pub(crate) actions: Arc<ActionRegistry>,
    pub(crate) keymaps: Arc<KeymapRegistry>,
    pub(crate) gutters: Arc<GlobalGutterRegistry>,
    pub(crate) decorations: Arc<GlobalDecorationRegistry>,
    pub(crate) layouts: Arc<GlobalLayoutRegistry>,
    pub(crate) globals: GlobalExtensions,
    pub(crate) server_snapshot: ServerSnapshot,
    pub(crate) watcher: FileWatcher,
    pub(crate) cwd: PathBuf,
}

/// What a [`RuntimeEnv`] is made of.
pub struct RuntimeParts {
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
    /// The directory keydo started in; what a window showing no file is rooted at.
    pub cwd: PathBuf,
}

#[cfg(any(feature = "runner", feature = "test-support", test))]
impl RuntimeEnv {
    pub fn new(parts: RuntimeParts) -> Self {
        let RuntimeParts {
            buffers,
            live_config,
            actions,
            keymaps,
            gutters,
            decorations,
            layouts,
            globals,
            server_snapshot,
            watcher,
            cwd,
        } = parts;
        Self {
            buffers: BufferReads(buffers),
            live_config,
            actions,
            keymaps,
            gutters,
            decorations,
            layouts,
            globals,
            server_snapshot,
            watcher,
            cwd,
        }
    }

    /// The same runtime reading its config from `live_config`.
    pub fn with_live_config(self, live_config: LiveConfig) -> Self {
        Self { live_config, ..self }
    }

    /// The same runtime with `actions` registered.
    pub fn with_actions(self, actions: ActionRegistry) -> Self {
        Self { actions: Arc::new(actions), ..self }
    }

    /// The same runtime rooting a window with no file at `cwd`.
    pub fn with_cwd(self, cwd: PathBuf) -> Self {
        Self { cwd, ..self }
    }

    pub fn buffers(&self) -> &Arc<BufferStore> {
        &self.buffers.0
    }

    pub fn live_config(&self) -> &LiveConfig {
        &self.live_config
    }

    pub fn actions(&self) -> &Arc<ActionRegistry> {
        &self.actions
    }

    pub fn keymaps(&self) -> &Arc<KeymapRegistry> {
        &self.keymaps
    }

    pub fn gutters(&self) -> &Arc<GlobalGutterRegistry> {
        &self.gutters
    }

    pub fn decorations(&self) -> &Arc<GlobalDecorationRegistry> {
        &self.decorations
    }

    pub fn layouts(&self) -> &Arc<GlobalLayoutRegistry> {
        &self.layouts
    }

    pub fn globals(&self) -> &GlobalExtensions {
        &self.globals
    }

    pub fn server_snapshot(&self) -> &ServerSnapshot {
        &self.server_snapshot
    }

    pub fn watcher(&self) -> &FileWatcher {
        &self.watcher
    }

    pub fn cwd(&self) -> &Path {
        &self.cwd
    }
}

/// What one call runs against: the runtime, the config as the call began, and every window.
pub(crate) struct Call<'a> {
    pub(crate) env: &'a RuntimeEnv,
    pub(crate) configured: Arc<ConfigSnapshot>,
    pub(crate) dispatch: &'a DispatchBus,
    pub(crate) lookup: &'a dyn WindowLookup,
}

/// A borrow of the call, which every context reads the runtime through.
#[derive(Clone, Copy)]
pub(crate) struct Rt<'a> {
    pub(crate) call: &'a Call<'a>,
}

impl<'a> Rt<'a> {
    pub(crate) fn env(self) -> &'a RuntimeEnv {
        self.call.env
    }
}

/// What a layout pass has fixed so far; a context made inside one answers from it.
#[derive(Clone, Copy)]
pub(crate) struct Pass<'a> {
    pub(crate) main: Rect,
    pub(crate) placed: &'a [Placed],
    pub(crate) cursor: &'a dyn Fn() -> Option<Position>,
}

/// The window a context reads, and the layout pass it is made in, if any.
#[derive(Clone, Copy)]
pub(crate) struct WindowAt<'a> {
    pub(crate) window: &'a Window,
    pub(crate) pass: Option<Pass<'a>>,
}

impl<'a> WindowAt<'a> {
    pub(crate) fn outside_a_pass(window: &'a Window) -> Self {
        Self { window, pass: None }
    }
}

/// The widget a context is for.
#[derive(Clone, Copy)]
pub struct Own<K> {
    pub(crate) id: WidgetId,
    pub(crate) mount: K,
}

impl Own<RenderOnly> {
    pub(crate) fn render_only(id: WidgetId) -> Self {
        Self { id, mount: RenderOnly }
    }
}

impl Own<Focus> {
    pub(crate) fn focus(id: WidgetId, mode: ModeId) -> Self {
        Self { id, mount: Focus { mode } }
    }
}

/// Window ops a call queued, applied after it.
#[derive(Default)]
pub(crate) struct Effects {
    pub(crate) pending: Vec<(WindowId, WindowOp)>,
}

// ===== Ctx =====

/// What a call reads: the runtime, and its window as the call began. See the
/// [module docs](self).
pub struct Ctx<'a, S: CtxScope> {
    rt: Rt<'a>,
    /// The call's window: `Some` whenever `S: Windowed`, and kept through [`Ctx::global`].
    home: Option<WindowAt<'a>>,
    own: S::Own,
}

impl<S: CtxScope> Clone for Ctx<'_, S> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<S: CtxScope> Copy for Ctx<'_, S> {}

impl<'a> Ctx<'a, Global> {
    /// The only context made with no window.
    pub(crate) fn windowless(rt: Rt<'a>) -> Self {
        Ctx { rt, home: None, own: () }
    }
}

impl<'a, S: Windowed> Ctx<'a, S> {
    pub(crate) fn at(rt: Rt<'a>, at: WindowAt<'a>, own: S::Own) -> Self {
        Ctx { rt, home: Some(at), own }
    }
}

impl<'a, S: CtxScope> Ctx<'a, S> {
    /// The open buffers, to read; writes are on [`CtxMut`].
    pub fn buffers(self) -> &'a BufferReads {
        &self.rt.env().buffers
    }

    /// The config as this call began.
    pub fn config(self) -> &'a Arc<GlobalConfig> {
        &self.rt.call.configured.config
    }

    /// Themes and the syntax loader, as this call began.
    pub fn runtime(self) -> &'a Arc<GlobalRuntime> {
        &self.rt.call.configured.runtime
    }

    /// Which config this call began with; changes on every reload.
    pub fn config_revision(self) -> u64 {
        self.rt.call.configured.revision
    }

    /// The handle to clone for anything that reads the config after this call, off the loop
    /// included.
    pub fn live_config(self) -> &'a LiveConfig {
        &self.rt.env().live_config
    }

    pub fn keymaps(self) -> &'a Arc<KeymapRegistry> {
        &self.rt.env().keymaps
    }

    pub fn action_registry(self) -> &'a ActionRegistry {
        &self.rt.env().actions
    }

    pub fn server(self) -> &'a ServerSnapshot {
        &self.rt.env().server_snapshot
    }

    /// The directory keydo started in; what a window showing no file is rooted at.
    pub fn cwd(self) -> &'a Path {
        &self.rt.env().cwd
    }

    pub fn layouts(self) -> &'a Arc<GlobalLayoutRegistry> {
        &self.rt.env().layouts
    }

    pub fn gutters(self) -> &'a GlobalGutterRegistry {
        &self.rt.env().gutters
    }

    pub fn decorations(self) -> &'a GlobalDecorationRegistry {
        &self.rt.env().decorations
    }

    pub fn watcher(self) -> &'a FileWatcher {
        &self.rt.env().watcher
    }

    /// Any open window, read as it stands; `None` once it has closed. A call reaches its own
    /// window through [`Ctx::in_window`].
    pub fn window_by_id(self, id: WindowId) -> Option<Ctx<'a, InWindow>> {
        let home = self.home.filter(|home| home.window.id == id);
        let at = match home {
            Some(home) => home,
            None => WindowAt::outside_a_pass(self.rt.call.lookup.window(id)?),
        };
        Some(Ctx::at(self.rt, at, ()))
    }

    /// The process-wide plugin state; `None`, logged, while a writer holds it.
    pub fn read_global_extensions(self) -> Option<RwLockReadGuard<'a, Extensions>> {
        self.rt.env().globals.try_read()
    }
}

impl<'a, S: Windowed> Ctx<'a, S> {
    fn home(self) -> WindowAt<'a> {
        match self.home {
            Some(at) => at,
            None => unreachable!("a context with a window scope is always made with its window"),
        }
    }

    pub(crate) fn window(self) -> &'a Window {
        self.home().window
    }

    pub fn window_id(self) -> WindowId {
        self.window().id
    }

    /// The whole window.
    pub fn window_area(self) -> Rect {
        self.window().full()
    }

    /// Where the main widget is drawn, clear of the docked widgets: `area_of` the main widget.
    pub fn main_area(self) -> Rect {
        let at = self.home();
        match at.pass {
            Some(pass) => pass.main,
            None => at.window.main_area(),
        }
    }

    /// Every widget placed by the time this is asked, and where. In a draw that is the whole
    /// window; while a floating widget is placed, the docked and main widgets and the floating
    /// widgets placed before it. In a handler it is the window laid out without the widget out
    /// for the call, so a float placed against that widget can answer otherwise than the frame.
    pub fn placed(self) -> impl Iterator<Item = Placed> + 'a {
        let at = self.home();
        match at.pass {
            Some(pass) => PlacedIter::Pass(pass.placed.iter()),
            None => PlacedIter::Laid(at.window.layout(self.rt).into_placed().into_iter()),
        }
    }

    /// Where `id` is drawn, as [`Ctx::placed`] answers. `None`: drawn nowhere, not in this
    /// window, or not placed yet.
    pub fn area_of(self, id: WidgetId) -> Option<Rect> {
        let at = self.home();
        match at.pass {
            Some(pass) => pass.placed.iter().find(|placed| placed.id == id).map(|p| p.area),
            None => at.window.area_of(self.rt, id),
        }
    }

    /// Where the focused widget shows its cursor, if it is drawn and shows one. In a handler for
    /// the focused widget, `None`: it is out of its slot.
    pub fn cursor(self) -> Option<Position> {
        let at = self.home();
        match at.pass {
            Some(pass) => (pass.cursor)(),
            None => at.window.layout(self.rt).cursor().map(|cursor| cursor.position()),
        }
    }

    /// The widget `handle` names. `None`: it was removed, or it is the widget out for this call.
    pub fn read<W: Renderable>(self, handle: Handle<W>) -> Option<&'a W> {
        self.window().widget_any(handle.id())?.downcast_ref::<W>()
    }

    /// The main widget as a `W`. `None`: the main widget is another type, or it is out for this
    /// call.
    pub fn read_main<W: Focusable>(self) -> Option<&'a W> {
        let window = self.window();
        window.widget_any(window.main_widget_id())?.downcast_ref::<W>()
    }

    /// Every widget of type `W` but the one out for this call, in no meaningful order.
    pub fn read_all<W: Renderable>(self) -> impl Iterator<Item = (Handle<W>, &'a W)> + 'a {
        let window = self.window();
        window.widget_ids().filter_map(move |id| {
            let widget = window.widget_any(id)?.downcast_ref::<W>()?;
            Some((Handle::new(id), widget))
        })
    }

    /// The focused widget, answered even while it is the one out for this call.
    pub fn focused_widget(self) -> ActiveWidget {
        self.window().focused_widget()
    }

    /// The main widget, which does not follow focus.
    pub fn main_widget(self) -> ActiveWidget {
        self.window().main_widget_info()
    }

    pub fn origin(self) -> &'a OriginContext {
        &self.window().origin
    }

    pub fn active_buffer_id(self) -> Option<BufferId> {
        self.window().active_buffer_id
    }

    /// This window's workspace root: its file's, or [`Ctx::cwd`] when it shows none.
    pub fn active_root(self) -> &'a Path {
        &self.window().active_root
    }

    /// The keys typed in this window that have not resolved, or that fired the running action.
    pub fn pending_keys(self) -> PendingKeysSnapshot {
        self.window().pending_keys()
    }

    /// Every attachment of type `A` on `host`, oldest first, leaving out one whose own action or
    /// settle is running.
    pub fn attached<A: Attachment>(self, host: Handle<A::Widget>) -> impl Iterator<Item = &'a A> {
        self.window().attached::<A>(FocusId::new(host.id()))
    }

    /// The attachment `handle` names, unless it is off or its own action or settle is running.
    pub fn attachment<A: Attachment>(self, handle: AttachmentHandle<A>) -> Option<&'a A> {
        self.window().attachment::<A>(handle.id())
    }

    /// The type of each attachment whose bindings are live over `host` now, oldest first.
    pub fn live_attachment_types(
        self,
        host: impl Into<WidgetId>,
    ) -> impl Iterator<Item = std::any::TypeId> + 'a {
        self.window().live_attachment_types(FocusId::new(host.into()))
    }

    /// This window's plugin state; `None`, logged, while a writer holds it.
    pub fn read_extensions(self) -> Option<RwLockReadGuard<'a, Extensions>> {
        self.window().read_extensions()
    }

    /// The same window, for no widget; a widget narrowed from reads itself as absent.
    pub fn in_window(self) -> Ctx<'a, InWindow> {
        Ctx::at(self.rt, self.home(), ())
    }

    /// The runtime only; [`Ctx::window_by_id`] still finds this call's window.
    pub fn global(self) -> Ctx<'a, Global> {
        Ctx { rt: self.rt, home: self.home, own: () }
    }
}

impl<W: Renderable> Ctx<'_, Of<W>> {
    /// The widget this is for; its id is `handle().id()`.
    pub fn handle(self) -> Handle<W> {
        Handle::new(self.own.id)
    }
}

impl<W: Focusable> Ctx<'_, Of<W>> {
    /// Its mode as the frame is drawn, or as the call began.
    pub fn mode(self) -> ModeId {
        self.own.mount.mode
    }
}

/// [`Ctx::placed`], borrowed from a layout pass or owned from a layout made for the call.
enum PlacedIter<'a> {
    Pass(std::slice::Iter<'a, Placed>),
    Laid(std::vec::IntoIter<Placed>),
}

impl Iterator for PlacedIter<'_> {
    type Item = Placed;

    fn next(&mut self) -> Option<Placed> {
        match self {
            PlacedIter::Pass(placed) => placed.next().copied(),
            PlacedIter::Laid(placed) => placed.next(),
        }
    }
}

// ===== CtxMut =====

/// What a call reads and queues. Only core makes one; reads come through `Deref` to [`Ctx`].
pub struct CtxMut<'a, S: CtxScope> {
    ctx: Ctx<'a, S>,
    effects: &'a mut Effects,
}

impl<'a, S: CtxScope> Deref for CtxMut<'a, S> {
    type Target = Ctx<'a, S>;

    fn deref(&self) -> &Ctx<'a, S> {
        &self.ctx
    }
}

impl<'a, S: CtxScope> CtxMut<'a, S> {
    pub(crate) fn new(ctx: Ctx<'a, S>, effects: &'a mut Effects) -> Self {
        Self { ctx, effects }
    }

    /// What this call reads, by value, to keep or pass on while this context queues writes.
    pub fn read_only(&self) -> Ctx<'a, S> {
        self.ctx
    }

    /// Gets messages onto the main loop. Sending only enqueues.
    pub fn dispatch(&self) -> &'a DispatchBus {
        self.ctx.rt.call.dispatch
    }

    /// Any open window to write to, this call's own included; `None` once it has closed.
    pub fn window_by_id_mut(&mut self, id: WindowId) -> Option<CtxMut<'_, InWindow>> {
        let ctx = self.ctx.window_by_id(id)?;
        Some(CtxMut { ctx, effects: self.effects })
    }

    /// The process-wide plugin state to write; lands at once. `None`, logged, while anyone else
    /// holds it.
    pub fn write_global_extensions(&mut self) -> Option<RwLockWriteGuard<'_, Extensions>> {
        self.ctx.rt.env().globals.try_write()
    }

    /// Opens `buffer`, announcing it with [`OpenedBuffer`]. Lands at once; showing it is
    /// [`CtxMut::set_active_buffer`].
    pub fn insert_buffer(&mut self, buffer: Buffer) -> BufferHandle {
        let handle = self.ctx.rt.env().buffers.0.insert(buffer);
        self.dispatch().dispatch_event::<OpenedBuffer>(handle.id());
        handle
    }

    /// Closes the buffer `id` names. Lands at once. Fails if it is not open, or a window or a
    /// handle still holds it.
    pub fn remove_buffer(&mut self, id: BufferId) -> Result<(), RemoveBufferError> {
        self.ctx.rt.env().buffers.0.remove(id)
    }

    /// Points open buffers at the files they moved to. Lands at once.
    pub fn retarget_buffers(
        &mut self,
        moves: &[(BufferId, PathBuf)],
    ) -> Vec<(Retarget, Arc<RwLock<Buffer>>)> {
        self.ctx.rt.env().buffers.0.retarget(moves)
    }
}

impl<W: Renderable> CtxMut<'_, Of<W>> {
    /// Where it is drawn as the window stood when this call began; `None`: drawn nowhere.
    pub fn area(&self) -> Option<Rect> {
        self.ctx.area_of(self.ctx.own.id)
    }

    /// Queues taking it out of its window.
    pub fn remove(&mut self) {
        let id = self.ctx.own.id;
        self.remove_widget(id);
    }
}

impl<W: Focusable> CtxMut<'_, Of<W>> {
    /// Its handle with its call-start mode, for the `attach` ops.
    pub fn active(&self) -> ActiveHandle<W> {
        ActiveHandle::new(self.ctx.handle(), self.ctx.mode())
    }
}

// ===== the seam =====

/// A widget out of its slot.
enum Slot<'a> {
    RenderOnly(&'a mut dyn Erased<RenderOnly>),
    Focus(&'a mut dyn ErasedFocus),
}

/// A widget of mount kind `K` taken out for a call, with what the call runs with.
pub struct Target<'a, K: Mount> {
    widget: Slot<'a>,
    rt: Rt<'a>,
    at: WindowAt<'a>,
    own: Own<K>,
    effects: &'a mut Effects,
}

impl<'a, K: Mount> Target<'a, K> {
    pub fn id(&self) -> WidgetId {
        self.own.id
    }

    /// Runs `f` on the widget as a `W`. `None`, logged, when it is not one.
    pub fn run<W: Renderable<Mount = K>, R>(
        self,
        f: impl FnOnce(&mut W, &mut CtxMut<'_, Of<W>>) -> R,
    ) -> Option<R> {
        let Target { widget, rt, at, own, effects } = self;
        let any = match widget {
            Slot::RenderOnly(widget) => widget.as_any_mut(),
            Slot::Focus(widget) => widget.as_any_mut(),
        };
        let Some(typed) = any.downcast_mut::<W>() else {
            tracing::error!(widget = own.id, "widget is not a {}", std::any::type_name::<W>());
            return None;
        };
        Some(f(typed, &mut CtxMut::new(Ctx::at(rt, at, own), effects)))
    }
}

impl<'a> Target<'a, RenderOnly> {
    pub(crate) fn render_only(
        widget: &'a mut dyn Erased<RenderOnly>,
        rt: Rt<'a>,
        at: WindowAt<'a>,
        id: WidgetId,
        effects: &'a mut Effects,
    ) -> Self {
        Self { widget: Slot::RenderOnly(widget), rt, at, own: Own::render_only(id), effects }
    }

    fn settle(self) {
        if let Slot::RenderOnly(widget) = self.widget {
            widget.settle(self.rt, self.at, self.own, self.effects);
        }
    }
}

impl<'a> Target<'a, Focus> {
    pub(crate) fn focus(
        widget: &'a mut dyn ErasedFocus,
        rt: Rt<'a>,
        at: WindowAt<'a>,
        own: Own<Focus>,
        effects: &'a mut Effects,
    ) -> Self {
        Self { widget: Slot::Focus(widget), rt, at, own, effects }
    }

    pub(crate) fn settle(self) {
        if let Slot::Focus(widget) = self.widget {
            widget.settle(self.rt, self.at, self.own, self.effects);
        }
    }

    pub(crate) fn handle_input(self, input: &crate::term::TerminalInput) {
        if let Slot::Focus(widget) = self.widget {
            widget.handle_input(input, self.rt, self.at, self.own, self.effects);
        }
    }
}

/// A widget of either kind taken out for a call.
pub enum Taken<'a> {
    RenderOnly(Target<'a, RenderOnly>),
    Focus(Target<'a, Focus>),
}

impl Taken<'_> {
    pub fn id(&self) -> WidgetId {
        match self {
            Taken::RenderOnly(target) => target.id(),
            Taken::Focus(target) => target.id(),
        }
    }

    /// Runs `f` on the widget as a `W`. `None`, logged, when it is not one.
    pub fn run<W: Renderable, R>(
        self,
        f: impl FnOnce(&mut W, &mut CtxMut<'_, Of<W>>) -> R,
    ) -> Option<R> {
        let id = self.id();
        match <W::Mount as crate::tui::widget::sealed::Sealed>::select(self) {
            Some(target) => target.run::<W, R>(f),
            None => {
                tracing::error!(widget = id, "widget is not a {}", std::any::type_name::<W>());
                None
            }
        }
    }

    pub(crate) fn settle(self) {
        match self {
            Taken::RenderOnly(target) => target.settle(),
            Taken::Focus(target) => target.settle(),
        }
    }
}
