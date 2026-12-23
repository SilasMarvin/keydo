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
//! | Call | Context |
//! |---|---|
//! | widget action, key claim, widget listener, settle | `CtxMut<Of<W>>` |
//! | plugin action, attachment's detached work | `CtxMut<InWindow>` |
//! | plugin event handler | `CtxMut<E::Scope>` |
//! | draw call, part | `Ctx<InWindow>` |
//! | layout, decoration and gutter providers | `Ctx<Global>`, with no window |
//!
//! [`Ctx::in_window`] and [`Ctx::global`] narrow a context. A method takes a [`Handle<W>`] where
//! what it returns or does depends on the widget's type, and `impl Into<WidgetId>` where not.
//!
//! Effects come in three classes, and each method says which it is:
//!
//! - Window ops are queued, and land in order once the action, event delivery or settle pass the
//!   call belongs to ends. A target gone by then is logged and skipped.
//! - Buffer-store writes and both extension bags land at once.
//! - Config, the active root and mode are as the call began. A call lays each window out once, the
//!   first time it asks where floats or the cursor are, and answers every later such read from it.
//!
//! A read of another window can show an edit that window's editors have not followed yet.

use std::any::TypeId;
use std::cell::RefCell;
use std::convert::Infallible;
use std::marker::PhantomData;
use std::ops::Deref;
use std::path::Path;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use ratatui::layout::Position;
use ratatui::layout::Rect;

use crate::action::Action;
use crate::action::registry::ActionRegistry;
use crate::action::request::ActionRequest;
use crate::action::request::ActionRequestError;
use crate::attachment::Attachment;
use crate::attachment::AttachmentHandle;
use crate::buffer::BufferId;
use crate::buffer::core::Buffer;
use crate::buffer::events::BufferOpened;
use crate::buffer::events::Retarget;
use crate::buffer::shared::SharedBuffer;
use crate::buffer::store::BufferHandle;
use crate::buffer::store::BufferReads;
use crate::buffer::store::BufferStore;
use crate::buffer::store::RemoveBufferError;
use crate::config::GlobalConfig;
use crate::dispatch::DispatchBus;
use crate::event::Event;
use crate::extensions::ExtensionsMut;
use crate::extensions::ExtensionsRef;
use crate::extensions::GlobalExtensions;
use crate::keymap::KeymapRegistry;
use crate::keymap::continuation::KeyContinuations;
use crate::live_config::ConfigSnapshot;
use crate::live_config::LiveConfig;
use crate::mode::ModeId;
use crate::multiplexer::ClientEnv;
use crate::runtime::GlobalRuntime;
use crate::server::ServerSnapshot;
use crate::term::TerminalInput;
use crate::tui::widget::Floatable;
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
use crate::tui::widget::sealed::Sealed;
use crate::watch::FileWatcher;
use crate::window::FocusId;
use crate::window::OriginContext;
use crate::window::PendingKeysSnapshot;
use crate::window::Window;
use crate::window::WindowId;
use crate::window::WindowLayout;
use crate::window::WindowOp;
use crate::window::handle::ActiveWidget;
use crate::window::handle::Handle;
use crate::workspace::WorkspaceRoots;

pub mod buffers;
pub mod factory;
pub mod ops;
#[cfg(test)]
mod tests;

// ===== scopes =====

pub(crate) mod scope {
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
#[doc(hidden)]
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
#[doc(hidden)]
pub trait WindowLookup {
    fn window(&self, window_id: WindowId) -> Option<&Window>;
}

/// The runtime's long-lived handles. Plugins never hold one; the runner and the test stage do.
#[doc(hidden)]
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
    pub(crate) roots: WorkspaceRoots,
}

/// What a [`RuntimeEnv`] is made of.
#[doc(hidden)]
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
            roots: WorkspaceRoots::default(),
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
    /// Each window this call has laid out, kept so every read in the call answers the same.
    laid: RefCell<Vec<(WindowId, Rc<WindowLayout>)>>,
}

impl<'a> Call<'a> {
    pub(crate) fn new(
        env: &'a RuntimeEnv,
        dispatch: &'a DispatchBus,
        lookup: &'a dyn WindowLookup,
    ) -> Self {
        let configured = env.live_config.load();
        Self { env, configured, dispatch, lookup, laid: RefCell::default() }
    }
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

    /// `window` laid out the first time this call asks, and the same layout after.
    fn laid(self, window: &Window) -> Rc<WindowLayout> {
        let cached = self.call.laid.borrow().iter().find(|(id, _)| *id == window.id).cloned();
        if let Some((_, layout)) = cached {
            return layout;
        }
        let layout = Rc::new(window.layout(self));
        self.call.laid.borrow_mut().push((window.id, Rc::clone(&layout)));
        layout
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

    /// Every mode's key bindings.
    pub fn keymaps(self) -> &'a Arc<KeymapRegistry> {
        &self.rt.env().keymaps
    }

    /// Every registered action, to look one up or resolve a request against.
    pub fn actions(self) -> &'a Arc<ActionRegistry> {
        &self.rt.env().actions
    }

    /// Which server this is and where it logs.
    pub fn server(self) -> &'a ServerSnapshot {
        &self.rt.env().server_snapshot
    }

    /// The directory keydo started in; what a window showing no file is rooted at.
    pub fn cwd(self) -> &'a Path {
        &self.rt.env().cwd
    }

    /// The providers that add virtual lines and text to a document's layout.
    pub fn layouts(self) -> &'a Arc<GlobalLayoutRegistry> {
        &self.rt.env().layouts
    }

    /// The gutter renderers a document can show beside its text.
    pub fn gutters(self) -> &'a Arc<GlobalGutterRegistry> {
        &self.rt.env().gutters
    }

    /// The providers that style ranges of a document's text.
    pub fn decorations(self) -> &'a Arc<GlobalDecorationRegistry> {
        &self.rt.env().decorations
    }

    /// The file watcher; a watch it starts lands at once.
    pub fn watcher(self) -> &'a FileWatcher {
        &self.rt.env().watcher
    }

    /// This context with no window of its own, as the document providers get it.
    pub(crate) fn without_window(self) -> Ctx<'a, Global> {
        Ctx::windowless(self.rt)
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
    pub fn read_global_extensions(self) -> Option<ExtensionsRef<'a>> {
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

    /// Whether this window's terminal has focus: `false` while the user is in another pane or
    /// application. Always `true` in a terminal that does not report focus.
    pub fn is_window_active(self) -> bool {
        self.window().is_active()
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

    /// Every widget placed and where. In `render`, the whole window; while a floating widget is
    /// placed, the docked and main widgets and the floats placed before it; in `Focusable::cursor`,
    /// the tiled widgets, or every float when focus floats; in a handler, the window as this call
    /// first laid it out, with the widget out for the call where it was placed.
    pub fn placed(self) -> impl Iterator<Item = Placed> + 'a {
        let at = self.home();
        match at.pass {
            Some(pass) => PlacedIter::Pass(pass.placed.iter()),
            None => PlacedIter::Laid(self.rt.laid(at.window), 0),
        }
    }

    /// Where `id` is drawn, as [`Ctx::placed`] answers. `None`: drawn nowhere, not in this
    /// window, or not placed yet.
    pub fn area_of(self, widget: impl Into<WidgetId>) -> Option<Rect> {
        let id = widget.into();
        let at = self.home();
        match at.pass {
            Some(pass) => pass.placed.iter().find(|placed| placed.id == id).map(|p| p.area),
            None => match at.window.tiled_area_of(id) {
                Some(area) => area,
                None => self.rt.laid(at.window).area_of(id),
            },
        }
    }

    /// Where the focused widget shows its cursor, if it is drawn and shows one. `None` in a call
    /// that has the focused widget out, in `Focusable::cursor`, and in `place` when focus floats.
    pub fn cursor(self) -> Option<Position> {
        let at = self.home();
        match at.pass {
            Some(pass) => (pass.cursor)(),
            None => self.rt.laid(at.window).cursor().map(|cursor| cursor.position()),
        }
    }

    /// The widget `handle` names. `None`: it was removed. Asking for the widget out for this call
    /// is a bug, caught in debug builds: the caller holds it already.
    pub fn read<W: Renderable>(self, handle: Handle<W>) -> Option<&'a W> {
        self.not_out(handle.id());
        self.window().widget_any(handle.id())?.downcast_ref::<W>()
    }

    /// The main widget as a `W`. `None`: the main widget is another type. Asking while it is out
    /// for this call is a bug, caught in debug builds.
    pub fn read_main<W: Focusable>(self) -> Option<&'a W> {
        let window = self.window();
        self.not_out(window.main_widget_id());
        window.widget_any(window.main_widget_id())?.downcast_ref::<W>()
    }

    /// Skipped in a layout pass: a float placed during a handler may read the widget that is out.
    fn not_out(self, id: WidgetId) {
        debug_assert!(
            self.home().pass.is_some() || self.window().out_for_call() != Some(id),
            "widget {id} read itself through its own context; it is out of its slot for this call"
        );
    }

    /// Every widget of type `W` but the one out for this call, in no meaningful order.
    pub fn read_all<W: Renderable>(self) -> impl Iterator<Item = (Handle<W>, &'a W)> + 'a {
        let window = self.window();
        window.widget_ids().filter_map(move |id| {
            let widget = window.widget_any(id)?.downcast_ref::<W>()?;
            Some((Handle::new(id), widget))
        })
    }

    /// The widget `widget` is attached to, in the mode it is in now. `None`: it is not attached.
    pub fn host_of(self, widget: impl Into<WidgetId>) -> Option<ActiveWidget> {
        let window = self.window();
        window.active_widget_optional(window.host_of(widget.into())?)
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
        self.window().active_buffer_id()
    }

    /// This window's workspace root: its file's, or [`Ctx::cwd`] when it shows none.
    pub fn active_root(self) -> &'a Path {
        &self.window().active_root
    }

    /// The workspace of the window that opened this one, or this window's if it has closed.
    pub fn origin_root(self) -> &'a Path {
        self.window_by_id(self.origin().window_id)
            .map_or_else(|| self.active_root(), |origin| origin.active_root())
    }

    /// The client environment of the window that opened this one, or this window's if it has
    /// closed.
    pub(crate) fn origin_client_env(self) -> &'a ClientEnv {
        self.window_by_id(self.origin().window_id)
            .map_or_else(|| &self.window().client_env, |origin| &origin.window().client_env)
    }

    /// The keys typed in this window that have not resolved, or that fired the running action.
    pub fn pending_keys(self) -> PendingKeysSnapshot {
        self.window().pending_keys()
    }

    /// What can follow the keys typed so far in this window, from every binding live in it, or
    /// `None` while no sequence is unfinished. A count alone, such as `3`, is not a sequence.
    pub fn key_continuations(self) -> Option<KeyContinuations> {
        self.window().key_continuations(self.keymaps())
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
    ) -> impl Iterator<Item = TypeId> + 'a {
        self.window().live_attachment_types(FocusId::new(host.into()))
    }

    /// This window's plugin state; `None`, logged, while a writer holds it.
    pub fn read_extensions(self) -> Option<ExtensionsRef<'a>> {
        self.window().read_extensions()
    }

    /// The same window, for no widget. A widget narrowed in its own handler reads itself as
    /// absent, since it is out of its slot.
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

    /// Where it is drawn, as [`Ctx::area_of`] answers for it; `None`: drawn nowhere.
    pub fn area(self) -> Option<Rect> {
        self.area_of(self.own.id)
    }
}

impl<W: Floatable> Ctx<'_, Of<W>> {
    /// The widget it is attached to, in the mode it is in now. `None`: it is not attached.
    pub fn host(self) -> Option<ActiveWidget> {
        self.host_of(self.own.id)
    }
}

impl<W: Focusable> Ctx<'_, Of<W>> {
    /// Its mode as the frame is drawn, or as the call began.
    pub fn mode(self) -> ModeId {
        self.own.mount.mode
    }
}

/// [`Ctx::placed`], borrowed from a layout pass or read from the layout kept for the call.
enum PlacedIter<'a> {
    Pass(std::slice::Iter<'a, Placed>),
    Laid(Rc<WindowLayout>, usize),
}

impl Iterator for PlacedIter<'_> {
    type Item = Placed;

    fn next(&mut self) -> Option<Placed> {
        match self {
            PlacedIter::Pass(placed) => placed.next().copied(),
            PlacedIter::Laid(layout, next) => {
                let placed = layout.placed().get(*next).copied();
                *next += 1;
                placed
            }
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
    pub fn write_global_extensions(&mut self) -> Option<ExtensionsMut<'_>> {
        self.ctx.rt.env().globals.try_write()
    }

    /// Opens `buffer`, announcing it with [`BufferOpened`]. Lands at once; showing it is
    /// [`CtxMut::set_active_buffer`].
    pub fn insert_buffer(&mut self, buffer: Buffer) -> BufferHandle {
        let handle = self.ctx.rt.env().buffers.0.insert(buffer);
        self.dispatch().dispatch_event::<BufferOpened>(handle.id());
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
    ) -> Vec<(Retarget, SharedBuffer)> {
        self.ctx.rt.env().buffers.0.retarget(moves)
    }
}

impl<S: CtxScope> CtxMut<'_, S> {
    /// Sends `A` with `params` to run in `window`, after this call.
    pub fn dispatch_action_in<A: Action>(&self, window: WindowId, params: impl Into<A::Params>) {
        self.dispatch().dispatch_action_in::<A>(window, params);
    }

    /// Resolves `request` and sends it to run in `window`, after this call. A command line that
    /// names nothing sends nothing.
    pub fn dispatch_request_in(
        &self,
        window: WindowId,
        request: ActionRequest,
    ) -> Result<(), ActionRequestError> {
        if let Some(invocation) = request.resolve(self.actions())? {
            self.dispatch().dispatch_invocation_in(window, invocation);
        }
        Ok(())
    }
}

impl<S: Windowed> CtxMut<'_, S> {
    /// Sends `A` with `params` to run in this window, after this call.
    pub fn dispatch_action_here<A: Action>(&self, params: impl Into<A::Params>) {
        self.dispatch_action_in::<A>(self.window_id(), params);
    }

    /// Resolves `request` and sends it to run in this window, after this call. A command line
    /// that names nothing sends nothing.
    pub fn dispatch_request_here(&self, request: ActionRequest) -> Result<(), ActionRequestError> {
        self.dispatch_request_in(self.window_id(), request)
    }

    /// Sends a window event to this window, after this call.
    pub fn dispatch_event_here<E: Event<Scope = InWindow>>(&self, payload: E::Payload) {
        self.dispatch().dispatch_event_in::<E>(self.window_id(), payload);
    }
}

impl<W: Renderable> CtxMut<'_, Of<W>> {
    /// Queues taking it out of its window.
    pub fn remove(&mut self) {
        let id = self.ctx.own.id;
        self.remove_widget(id);
    }
}

// ===== the seam =====

/// A widget out of its slot.
enum Slot<'a> {
    RenderOnly(&'a mut dyn Erased<RenderOnly>),
    Focus(&'a mut dyn ErasedFocus),
}

/// A widget of mount kind `K` taken out for a call, with what the call runs with.
#[doc(hidden)]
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
            tracing::error!(widget = %own.id, "widget is not a {}", std::any::type_name::<W>());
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

    pub(crate) fn handle_input(self, input: &TerminalInput) {
        if let Slot::Focus(widget) = self.widget {
            widget.handle_input(input, self.rt, self.at, self.own, self.effects);
        }
    }
}

/// A widget of either kind taken out for a call.
#[doc(hidden)]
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
        match <W::Mount as Sealed>::select(self) {
            Some(target) => target.run::<W, R>(f),
            None => {
                tracing::error!(widget = %id, "widget is not a {}", std::any::type_name::<W>());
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
