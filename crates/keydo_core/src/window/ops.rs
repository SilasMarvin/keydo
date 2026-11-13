use std::any::TypeId;
use std::marker::PhantomData;

use parking_lot::RwLockReadGuard;
use parking_lot::RwLockWriteGuard;
use ratatui::layout::Rect;
use snafu::location;

use super::pending_keys::PendingKeysSnapshot;
use crate::attachment::Attached;
use crate::attachment::Attachment;
use crate::attachment::AttachmentHandle;
use crate::attachment::AttachmentId;
use crate::attachment::Lifetime;
use crate::buffer::BufferId;
use crate::buffer::store::BufferHandle;
use crate::event::KeydoEvent;
use crate::extensions::Extensions;
use crate::mode::ModeId;
use crate::selection::Selection;
use crate::tui::widget::DockPosition;
use crate::tui::widget::Floatable;
use crate::tui::widget::FloatingFocusEntry;
use crate::tui::widget::FloatingRenderOnlyEntry;
use crate::tui::widget::FocusEntry;
use crate::tui::widget::Focusable;
use crate::tui::widget::RenderOnlyEntry;
use crate::tui::widget::Renderable;
use crate::tui::widget::WidgetId;
use crate::window::ActiveHandle;
use crate::window::ActiveWidget;
use crate::window::AttachedFloat;
use crate::window::FocusHandle;
use crate::window::FocusId;
use crate::window::OriginContext;
use crate::window::RenderHandle;
use crate::window::Window;
use crate::window::WindowError;
use crate::window::WindowId;
use crate::window::commands::ReachFn;
use crate::window::commands::WindowOp;
use crate::window::listener::EventHandler;
use crate::window::listener::EventListenerWrapper;
use crate::window::listener::RunnableEventListener;

/// Downcast a resolved widget to `W` and apply the reach closure, or log and
/// drop it on a type mismatch.
fn apply_reach<W: 'static>(any: &mut dyn std::any::Any, f: impl FnOnce(&mut W)) {
    match any.downcast_mut::<W>() {
        Some(w) => f(w),
        None => {
            tracing::debug!(
                expected = std::any::type_name::<W>(),
                "reach: widget is not the expected type"
            )
        }
    }
}

/// Box a typed reach closure into the type-erased form `WindowOp::WithWidget`
/// carries. The closure runs during drain; it has no re-entry into the queue.
fn boxed_reach<W: 'static>(f: impl FnOnce(&mut W) + Send + 'static) -> ReachFn {
    Box::new(move |any| apply_reach(any, f))
}

/// A view over a window for a render or execution context. Reads only: writes go through a
/// [`WindowContext`], which only a handler is given.
pub struct WindowView<'a> {
    window: &'a Window,
}

impl<'a> WindowView<'a> {
    pub fn new(window: &'a Window) -> Self {
        Self { window }
    }

    // ----- Live widget reads -----
    // In a handler these exclude the in-flight widget: it is detached for the
    // duration, so a widget never sees itself here — it already holds its own
    // `&mut`. A draw holds nothing out, and sees every widget.

    /// The focusable widget `handle` names, if it is present and still of type
    /// `W`. The read counterpart to [`WindowContext::with_focus`].
    ///
    /// `None` means one of: the widget was removed, it is the widget currently
    /// in flight (you cannot read yourself — you already hold its `&mut`), or its
    /// type no longer matches.
    pub fn read_focus<W: Focusable>(&self, handle: FocusHandle<W>) -> Option<&W> {
        self.window.read_focus(handle)
    }

    /// The renderable widget `handle` names. Same `None` cases as
    /// [`Self::read_focus`].
    pub fn read_render<W: Renderable>(&self, handle: RenderHandle<W>) -> Option<&W> {
        self.window.read_render(handle)
    }

    /// Every present focusable widget of concrete type `W`, paired with the
    /// handle that addresses it — so a scan can feed
    /// [`WindowContext::with_focus`] without a second lookup.
    ///
    /// Yields in a stable layout order (main, then docked by priority, then
    /// floating by z-index), but that order carries **no semantic ranking**:
    /// `.next()` is not "the important one". For the window's primary surface use
    /// [`Self::main_ref`]; for the widget the user is typing into, resolve
    /// [`Self::focused_widget`].
    pub fn iter_focus<W: Focusable>(&self) -> impl Iterator<Item = (FocusHandle<W>, &W)> + '_ {
        self.window.iter_focus::<W>()
    }

    /// Every present renderable widget of concrete type `W` (including focus
    /// widgets, which are renderable too), paired with its handle. See
    /// [`Self::iter_focus`] for the ordering caveat.
    pub fn iter_render<W: Renderable>(&self) -> impl Iterator<Item = (RenderHandle<W>, &W)> + '_ {
        self.window.iter_render::<W>()
    }

    /// The main widget as `&W`, or `None` if the main widget isn't a `W` (a
    /// splash screen, say) or is the one in flight. This is the window's primary
    /// surface — distinct from [`Self::focused_widget`].
    ///
    /// Unlike [`Self::read_focus`], a type mismatch here is an ordinary answer
    /// rather than a bug, so it is not logged.
    pub fn main_ref<W: Focusable>(&self) -> Option<&W> {
        self.window.main_ref::<W>()
    }

    /// Every attachment of type `A` on `host`, oldest first, leaving out one whose own action or
    /// settle is running.
    pub fn attached<A: Attachment>(
        &self,
        host: FocusHandle<A::Widget>,
    ) -> impl Iterator<Item = &A> + '_ {
        self.window.attached::<A>(host.id())
    }

    /// The type of each state whose bindings are live over `host` now, oldest first.
    pub fn live_attachment_types(&self, host: FocusId) -> impl Iterator<Item = TypeId> + '_ {
        self.window.live_attachment_types(host)
    }

    /// The attachment `handle` names, unless it is off or its own action or settle is running.
    pub fn attachment<A: Attachment>(&self, handle: AttachmentHandle<A>) -> Option<&A> {
        self.window.attachment::<A>(handle.id())
    }

    // ----- Scalars, read live off the window -----

    pub fn origin(&self) -> &OriginContext {
        &self.window.origin
    }

    pub fn active_buffer_id(&self) -> Option<BufferId> {
        self.window.active_buffer_id
    }

    pub fn pending_keys(&self) -> PendingKeysSnapshot {
        self.window.pending_keys()
    }

    /// See [`Window::read_extensions`].
    pub fn read_extensions(&self) -> Option<RwLockReadGuard<'_, Extensions>> {
        self.window.read_extensions()
    }

    /// Where the docked or main widget `widget` is drawn, as the window stands. `None` for a
    /// floating widget: inside [`Floatable::place`], [`FloatSpace::area_of`] answers for every
    /// widget beneath.
    ///
    /// [`FloatSpace::area_of`]: crate::tui::widget::FloatSpace::area_of
    pub fn area_of(&self, widget: WidgetId) -> Option<Rect> {
        self.window.area_of(widget)
    }

    /// The window this reads.
    pub fn id(&self) -> WindowId {
        self.window.id
    }

    /// The whole window.
    pub fn full(&self) -> Rect {
        self.window.full()
    }

    /// The window's focused widget, never a floating attachment. Correct even while it is detached.
    pub fn focused_widget(&self) -> ActiveWidget {
        self.window.focused_widget()
    }

    /// The window's main widget, which does *not* follow focus. Use this when
    /// describing the window itself (a status line) rather than what currently
    /// has keyboard focus. Pair with [`ActiveWidget::typed`] for a handle, or use
    /// [`Self::main_ref`] to go straight to the widget.
    pub fn main_widget(&self) -> ActiveWidget {
        self.window.main_widget_info()
    }
}

/// The unified plugin-facing execution window context: a [`WindowView`] plus a
/// deferred-write queue. Reads delegate to the view; writes push [`WindowOp`]s
/// that the runtime drains after the handler returns.
pub struct WindowContext<'a> {
    view: WindowView<'a>,
    pending: &'a mut Vec<(WindowId, WindowOp)>,
}

/// Every read on [`WindowView`] is available on a [`WindowContext`] directly.
/// `Deref` rather than a wall of forwarding methods: the context *is* the view
/// plus a write queue.
impl<'a> std::ops::Deref for WindowContext<'a> {
    type Target = WindowView<'a>;

    fn deref(&self) -> &Self::Target {
        &self.view
    }
}

impl<'a> WindowContext<'a> {
    pub fn new(view: WindowView<'a>, pending: &'a mut Vec<(WindowId, WindowOp)>) -> Self {
        Self { view, pending }
    }

    fn queue(&mut self, op: WindowOp) {
        self.pending.push((self.view.id(), op));
    }

    /// See [`Window::write_extensions`]. Writes land at once, unlike the queued ops.
    pub fn write_extensions(&self) -> Option<RwLockWriteGuard<'_, Extensions>> {
        self.view.window.write_extensions()
    }

    // ----- Queued writes -----

    pub fn add_docked_render_only<T: Renderable>(
        &mut self,
        widget: T,
        position: DockPosition,
        size: u16,
        priority: u8,
    ) -> RenderHandle<T> {
        let widget_id = rand::random();
        let widget_type = TypeId::of::<T>();
        let entry = RenderOnlyEntry { widget: Box::new(widget), widget_type };
        self.queue(WindowOp::AddDockedRenderOnly {
            widget_id,
            widget: entry,
            position,
            size,
            priority,
        });
        RenderHandle::new(widget_id)
    }

    pub fn add_docked_focus<M: crate::mode::Mode>(
        &mut self,
        widget: M::Widget,
        position: DockPosition,
        size: u16,
        priority: u8,
    ) -> FocusHandle<M::Widget>
    where
        M::Widget: Focusable,
    {
        let widget_id = rand::random();
        let focus_id = FocusId::new(widget_id);
        let mode = ModeId::new(M::ID);
        let entry = FocusEntry::new(Box::new(widget), mode);
        self.queue(WindowOp::AddDockedFocus { focus_id, widget: entry, position, size, priority });
        FocusHandle::new(focus_id)
    }

    pub fn add_floating_render_only<T: Renderable + Floatable>(
        &mut self,
        widget: T,
        z_index: u8,
    ) -> RenderHandle<T> {
        let widget_id = rand::random();
        let widget_type = TypeId::of::<T>();
        let entry = FloatingRenderOnlyEntry { widget: Box::new(widget), widget_type };
        self.queue(WindowOp::AddFloatingRenderOnly { widget_id, widget: entry, z_index });
        RenderHandle::new(widget_id)
    }

    pub fn add_floating_focus<M: crate::mode::Mode>(
        &mut self,
        widget: M::Widget,
        z_index: u8,
    ) -> FocusHandle<M::Widget>
    where
        M::Widget: Focusable + Floatable,
    {
        let widget_id = rand::random();
        let focus_id = FocusId::new(widget_id);
        let mode = ModeId::new(M::ID);
        let entry = FloatingFocusEntry::new(Box::new(widget), mode);
        self.queue(WindowOp::AddFloatingFocus { focus_id, widget: entry, z_index });
        FocusHandle::new(focus_id)
    }

    /// Attaches `attachment` to `host` for `lifetime`, unless by then `host` is gone or itself
    /// attached, or a mode-bound `lifetime` has already ended. Its bindings lie over `host`'s and
    /// any attached before it.
    pub fn attach<A: Attachment>(
        &mut self,
        host: ActiveHandle<A::Widget>,
        attachment: A,
        lifetime: Lifetime,
    ) -> AttachmentHandle<A> {
        let id = AttachmentId::next();
        let attached = Attached::state(id, host.handle.id(), host.mode, lifetime, attachment);
        self.queue(WindowOp::Attach { attached });
        AttachmentHandle::new(id)
    }

    /// Mounts `widget` attached to `host` for `lifetime`, on the terms of [`Self::attach`]. Its
    /// bindings in `M` lie over `host`'s and any attached before it; it never takes focus, and
    /// comes down as it comes off.
    pub fn attach_floating_focus<M: crate::mode::Mode, H: Focusable>(
        &mut self,
        host: ActiveHandle<H>,
        widget: M::Widget,
        z_index: u8,
        lifetime: Lifetime,
    ) -> AttachedFloat<M::Widget>
    where
        M::Widget: Focusable + Floatable,
    {
        let focus_id = FocusId::new(rand::random());
        let mode = ModeId::new(M::ID);
        let entry = FloatingFocusEntry::new(Box::new(widget), mode);
        let attached =
            Attached::floating(host.handle.id(), host.mode, lifetime, focus_id.widget_id());
        self.queue(WindowOp::AttachFloating { attached, widget: entry.into(), z_index });
        AttachedFloat { handle: FocusHandle::new(focus_id), mode }
    }

    /// Mounts `widget`, which takes no keys, attached to `host` for `lifetime`, on the terms of
    /// [`Self::attach`]. It comes down as it comes off, and its [`FloatSpace::host`] is `host`.
    ///
    /// [`FloatSpace::host`]: crate::tui::widget::FloatSpace::host
    pub fn attach_floating_render_only<T: Renderable + Floatable, H: Focusable>(
        &mut self,
        host: ActiveHandle<H>,
        widget: T,
        z_index: u8,
        lifetime: Lifetime,
    ) -> RenderHandle<T> {
        let widget_id = rand::random();
        let entry =
            FloatingRenderOnlyEntry { widget: Box::new(widget), widget_type: TypeId::of::<T>() };
        let attached = Attached::floating(host.handle.id(), host.mode, lifetime, widget_id);
        self.queue(WindowOp::AttachFloating { attached, widget: entry.into(), z_index });
        RenderHandle::new(widget_id)
    }

    /// Mounts `widget`, which takes no keys, on the floating widget `host` for as long as `host`
    /// is up. It is placed just above `host` whatever the z-indexes, and its
    /// [`FloatSpace::host`] is `host`.
    ///
    /// [`FloatSpace::host`]: crate::tui::widget::FloatSpace::host
    pub fn attach_floating_render_only_to<T: Renderable + Floatable, H: Focusable>(
        &mut self,
        host: AttachedFloat<H>,
        widget: T,
        z_index: u8,
    ) -> RenderHandle<T> {
        let host = ActiveHandle { handle: host.handle, mode: host.mode };
        self.attach_floating_render_only(host, widget, z_index, Lifetime::UntilDetached)
    }

    /// Takes the attachment `handle` names off its widget.
    pub fn detach<A: Attachment>(&mut self, handle: AttachmentHandle<A>) {
        self.queue(WindowOp::Detach { id: handle.id() });
    }

    /// Imperative reach against an attachment's state. See [`WindowContext::with_focus`].
    pub fn with_attachment<A: Attachment>(
        &mut self,
        handle: AttachmentHandle<A>,
        f: impl FnOnce(&mut A) + Send + 'static,
    ) {
        self.queue(WindowOp::WithAttachment { id: handle.id(), f: boxed_reach(f) });
    }

    pub fn set_main_focus<M: crate::mode::Mode>(
        &mut self,
        widget: M::Widget,
    ) -> FocusHandle<M::Widget>
    where
        M::Widget: Focusable,
    {
        let widget_id = rand::random();
        let focus_id = FocusId::new(widget_id);
        let mode = ModeId::new(M::ID);
        let entry = FocusEntry::new(Box::new(widget), mode);
        self.queue(WindowOp::SetMain { focus_id, widget: entry });
        FocusHandle::new(focus_id)
    }

    pub fn remove_widget(&mut self, widget_id: WidgetId) {
        self.queue(WindowOp::RemoveWidget { widget_id });
    }

    /// Imperative reach: run `f` against the focusable widget addressed by
    /// `handle`. Write-only — `f` cannot return a value. A no-op if the widget
    /// is gone or its type no longer matches `W`. Queued; runs at drain time.
    pub fn with_focus<W: Focusable>(
        &mut self,
        handle: FocusHandle<W>,
        f: impl FnOnce(&mut W) + Send + 'static,
    ) {
        self.queue(WindowOp::WithWidget { widget_id: handle.id().widget_id(), f: boxed_reach(f) });
    }

    /// Imperative reach against a render-only widget. See [`WindowContext::with_focus`].
    pub fn with_render<W: Renderable>(
        &mut self,
        handle: RenderHandle<W>,
        f: impl FnOnce(&mut W) + Send + 'static,
    ) {
        self.queue(WindowOp::WithWidget { widget_id: handle.id(), f: boxed_reach(f) });
    }

    pub fn set_focus<W: Focusable>(&mut self, handle: FocusHandle<W>) -> Result<(), WindowError> {
        self.queue(WindowOp::SetFocus { focus_id: handle.id() });
        Ok(())
    }

    pub fn push_mode<W: Focusable>(
        &mut self,
        handle: FocusHandle<W>,
        mode: ModeId,
    ) -> Result<(), WindowError> {
        let focus_id = handle.id();
        let expected = handle.widget_type_id();
        let Some(metadata) = crate::mode::mode_registry().get(mode) else {
            return Err(WindowError::UnknownModeId { location: location!(), mode });
        };
        if metadata.widget_type != expected {
            return Err(WindowError::IncompatibleModeWidget {
                location: location!(),
                mode,
                expected_widget: expected,
                actual_widget: metadata.widget_type,
            });
        }
        self.queue(WindowOp::PushMode { focus_id, mode });
        Ok(())
    }

    pub fn set_mode<W: Focusable>(
        &mut self,
        handle: FocusHandle<W>,
        mode: ModeId,
    ) -> Result<(), WindowError> {
        let focus_id = handle.id();
        let expected = handle.widget_type_id();
        let Some(metadata) = crate::mode::mode_registry().get(mode) else {
            return Err(WindowError::UnknownModeId { location: location!(), mode });
        };
        if metadata.widget_type != expected {
            return Err(WindowError::IncompatibleModeWidget {
                location: location!(),
                mode,
                expected_widget: expected,
                actual_widget: metadata.widget_type,
            });
        }
        self.queue(WindowOp::SetMode { focus_id, mode });
        Ok(())
    }

    pub fn pop_mode<W: Focusable>(
        &mut self,
        handle: FocusHandle<W>,
    ) -> Result<Option<ModeId>, WindowError> {
        self.queue(WindowOp::PopMode { focus_id: handle.id() });
        // The pop happens when the queue drains, after this handler returns, so
        // the popped mode is not knowable here. Always `None`.
        Ok(None)
    }

    pub fn set_active_buffer(&mut self, handle: BufferHandle) {
        self.queue(WindowOp::SetActiveBuffer { handle });
    }

    pub fn set_active_buffer_with_selection(&mut self, handle: BufferHandle, selection: Selection) {
        self.queue(WindowOp::SetActiveBufferWithSelection { handle, selection });
    }

    pub fn register_listener(
        &mut self,
        event_type: TypeId,
        widget_id: WidgetId,
        widget_type: TypeId,
        listener: Box<dyn RunnableEventListener>,
    ) {
        self.queue(WindowOp::RegisterListener { event_type, widget_id, widget_type, listener });
    }

    pub fn unregister_listener(&mut self, event_type: TypeId, widget_id: WidgetId) {
        self.queue(WindowOp::UnregisterListener { event_type, widget_id });
    }

    pub fn off<E: KeydoEvent>(&mut self, widget_id: WidgetId) {
        self.unregister_listener(TypeId::of::<E>(), widget_id);
    }

    /// Builder returned by `on::<E>()` event-listener registration.
    pub fn on<E: KeydoEvent>(&mut self) -> WindowEventBinder<'_, 'a, E> {
        WindowEventBinder { ctx: self, _marker: PhantomData }
    }
}

/// Builder returned by `WindowContext::on::<E>()`. Picks the target widget
/// (render or focus), then `call(handler)` registers the listener.
pub struct WindowEventBinder<'ops, 'ctx, E: KeydoEvent> {
    ctx: &'ops mut WindowContext<'ctx>,
    _marker: PhantomData<E>,
}

impl<'ops, 'ctx, E: KeydoEvent> WindowEventBinder<'ops, 'ctx, E> {
    pub fn target_render<W: Renderable>(
        self,
        handle: RenderHandle<W>,
    ) -> WindowEventBinderWithTarget<'ops, 'ctx, E, W> {
        WindowEventBinderWithTarget {
            ctx: self.ctx,
            widget_id: handle.id(),
            widget_type: handle.widget_type_id(),
            _marker: PhantomData,
        }
    }

    pub fn target_focus<W: Focusable>(
        self,
        handle: FocusHandle<W>,
    ) -> WindowEventBinderWithTarget<'ops, 'ctx, E, W> {
        WindowEventBinderWithTarget {
            ctx: self.ctx,
            widget_id: handle.id().widget_id(),
            widget_type: handle.widget_type_id(),
            _marker: PhantomData,
        }
    }

    /// Wire an event listener for a widget by its raw widget ID. Use this
    /// when you have a `WidgetId` (u64) rather than a `FocusHandle<W>`.
    pub fn target_focus_raw<W: Focusable>(
        self,
        widget_id: u64,
    ) -> WindowEventBinderWithTarget<'ops, 'ctx, E, W> {
        WindowEventBinderWithTarget {
            ctx: self.ctx,
            widget_id,
            widget_type: TypeId::of::<W>(),
            _marker: PhantomData,
        }
    }
}

pub struct WindowEventBinderWithTarget<'ops, 'ctx, E: KeydoEvent, W: Send + Sync + 'static> {
    ctx: &'ops mut WindowContext<'ctx>,
    widget_id: WidgetId,
    widget_type: TypeId,
    _marker: PhantomData<(E, W)>,
}

impl<'ops, 'ctx, E: KeydoEvent, W: Send + Sync + 'static>
    WindowEventBinderWithTarget<'ops, 'ctx, E, W>
{
    pub fn call<H, M>(self, handler: H)
    where
        M: Send + Sync + 'static,
        H: EventHandler<E, W, M>,
    {
        let event_type = TypeId::of::<E>();
        let wrapper: EventListenerWrapper<E, W, M> = EventListenerWrapper {
            _widget_type: PhantomData,
            _event_type: PhantomData,
            listener: Box::new(handler),
        };
        self.ctx.register_listener(event_type, self.widget_id, self.widget_type, Box::new(wrapper));
    }
}
