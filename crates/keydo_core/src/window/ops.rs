use std::any::TypeId;
use std::marker::PhantomData;
use std::sync::Arc;

use snafu::location;

use crate::buffer::BufferId;
use crate::buffer::store::BufferHandle;
use crate::event::KeydoEvent;
use crate::keymap::PendingKeysSnapshot;
use crate::mode::ModeId;
use crate::selection::Selection;
use crate::tui::widget::DockPosition;
use crate::tui::widget::Floatable;
use crate::tui::widget::FloatingFocusEntry;
use crate::tui::widget::FloatingRenderEntry;
use crate::tui::widget::FocusEntry;
use crate::tui::widget::Focusable;
use crate::tui::widget::RenderEntry;
use crate::tui::widget::Renderable;
use crate::tui::widget::WidgetId;
use crate::window::ActiveWidget;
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

/// Read-only view over a window for a render or execution context. Pairs the
/// live `&Window` — with the in-flight widget detached, so the widget-scan
/// methods never alias its `&mut` — with the frame's pending-key snapshot.
///
/// This is the single window read surface. [`WindowContext`] wraps it and adds
/// the deferred-write queue; the render path exposes it directly.
pub struct WindowView<'a> {
    window: &'a Window,
    pending_keys: &'a PendingKeysSnapshot,
}

impl<'a> WindowView<'a> {
    pub fn new(window: &'a Window, pending_keys: &'a PendingKeysSnapshot) -> Self {
        Self { window, pending_keys }
    }

    // ----- Live widget reads -----
    // All of these exclude the in-flight widget: it is detached for the duration
    // of its own render/handler, so a widget never sees itself here — it already
    // holds its own `&mut`.

    /// The focusable widget `handle` names. The read counterpart to
    /// [`WindowContext::with_focus`]. See [`Window::read_focus`].
    pub fn read_focus<W: Focusable>(&self, handle: FocusHandle<W>) -> Option<&W> {
        self.window.read_focus(handle)
    }

    /// The renderable widget `handle` names. See [`Window::read_render`].
    pub fn read_render<W: Renderable>(&self, handle: RenderHandle<W>) -> Option<&W> {
        self.window.read_render(handle)
    }

    /// Every focusable widget of type `W`, paired with its handle. Layout order,
    /// no semantic ranking — see [`Window::iter_focus`].
    pub fn iter_focus<W: Focusable>(&self) -> impl Iterator<Item = (FocusHandle<W>, &W)> + '_ {
        self.window.iter_focus::<W>()
    }

    /// Every renderable widget of type `W`, paired with its handle. See
    /// [`Window::iter_render`].
    pub fn iter_render<W: Renderable>(&self) -> impl Iterator<Item = (RenderHandle<W>, &W)> + '_ {
        self.window.iter_render::<W>()
    }

    /// The main widget as `&W`, or `None` if it isn't one. The window's primary
    /// surface. See [`Window::main_ref`].
    pub fn main_ref<W: Focusable>(&self) -> Option<&W> {
        self.window.main_ref::<W>()
    }

    // ----- Scalars, read live off the window -----

    pub fn id(&self) -> WindowId {
        self.window.origin.window_id
    }

    pub fn origin(&self) -> &OriginContext {
        &self.window.origin
    }

    pub fn active_buffer_id(&self) -> Option<BufferId> {
        self.window.active_buffer_id
    }

    pub fn pending_keys(&self) -> &PendingKeysSnapshot {
        self.pending_keys
    }

    /// The window's focused widget — follows overlays (a floating picker, say).
    /// Correct even when the focused widget is the one currently detached; see
    /// [`Window::focused_widget`].
    pub fn focused_widget(&self) -> ActiveWidget {
        self.window.focused_widget()
    }

    /// The window's main widget, which does *not* follow overlays. Use this when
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
    pending: &'a mut Vec<WindowOp>,
}

impl<'a> WindowContext<'a> {
    pub fn new(view: WindowView<'a>, pending: &'a mut Vec<WindowOp>) -> Self {
        Self { view, pending }
    }

    // ----- Reads (forwarded to the view) -----

    pub fn read_focus<W: Focusable>(&self, handle: FocusHandle<W>) -> Option<&W> {
        self.view.read_focus(handle)
    }

    pub fn read_render<W: Renderable>(&self, handle: RenderHandle<W>) -> Option<&W> {
        self.view.read_render(handle)
    }

    pub fn iter_focus<W: Focusable>(&self) -> impl Iterator<Item = (FocusHandle<W>, &W)> + '_ {
        self.view.iter_focus::<W>()
    }

    pub fn iter_render<W: Renderable>(&self) -> impl Iterator<Item = (RenderHandle<W>, &W)> + '_ {
        self.view.iter_render::<W>()
    }

    pub fn main_ref<W: Focusable>(&self) -> Option<&W> {
        self.view.main_ref::<W>()
    }

    pub fn main_widget(&self) -> ActiveWidget {
        self.view.main_widget()
    }

    pub fn id(&self) -> WindowId {
        self.view.id()
    }

    pub fn origin(&self) -> &OriginContext {
        self.view.origin()
    }

    pub fn active_buffer_id(&self) -> Option<BufferId> {
        self.view.active_buffer_id()
    }

    pub fn pending_keys(&self) -> &PendingKeysSnapshot {
        self.view.pending_keys()
    }

    pub fn focused_widget(&self) -> ActiveWidget {
        self.view.focused_widget()
    }

    // ----- Queued writes -----

    pub fn add_docked_render<T: Renderable>(
        &mut self,
        widget: T,
        position: DockPosition,
        size: u16,
        priority: u8,
    ) -> RenderHandle<T> {
        let widget_id = rand::random();
        let widget_type = TypeId::of::<T>();
        let entry = RenderEntry { widget: Box::new(widget), widget_type };
        self.pending.push(WindowOp::AddDockedRender {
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
        self.pending.push(WindowOp::AddDockedFocus {
            focus_id,
            widget: entry,
            position,
            size,
            priority,
        });
        FocusHandle::new(focus_id)
    }

    pub fn add_floating_render<T: Renderable + Floatable>(
        &mut self,
        widget: T,
        z_index: u8,
    ) -> RenderHandle<T> {
        let widget_id = rand::random();
        let widget_type = TypeId::of::<T>();
        let entry = FloatingRenderEntry { widget: Box::new(widget), widget_type };
        self.pending.push(WindowOp::AddFloatingRender { widget_id, widget: entry, z_index });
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
        self.pending.push(WindowOp::AddFloatingFocus { focus_id, widget: entry, z_index });
        FocusHandle::new(focus_id)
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
        self.pending.push(WindowOp::SetMain { focus_id, widget: entry });
        FocusHandle::new(focus_id)
    }

    pub fn remove_widget(&mut self, widget_id: WidgetId) {
        self.pending.push(WindowOp::RemoveWidget { widget_id });
    }

    /// Imperative reach: run `f` against the focusable widget addressed by
    /// `handle`. Write-only — `f` cannot return a value. A no-op if the widget
    /// is gone or its type no longer matches `W`. Queued; runs at drain time.
    pub fn with_focus<W: Focusable>(
        &mut self,
        handle: FocusHandle<W>,
        f: impl FnOnce(&mut W) + Send + 'static,
    ) {
        self.pending
            .push(WindowOp::WithWidget { widget_id: handle.id().widget_id(), f: boxed_reach(f) });
    }

    /// Imperative reach against a render-only widget. See [`WindowContext::with_focus`].
    pub fn with_render<W: Renderable>(
        &mut self,
        handle: RenderHandle<W>,
        f: impl FnOnce(&mut W) + Send + 'static,
    ) {
        self.pending.push(WindowOp::WithWidget { widget_id: handle.id(), f: boxed_reach(f) });
    }

    pub fn set_focus<W: Focusable>(&mut self, handle: FocusHandle<W>) -> Result<(), WindowError> {
        self.pending.push(WindowOp::SetFocus { focus_id: handle.id() });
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
        self.pending.push(WindowOp::PushMode { focus_id, mode });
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
        self.pending.push(WindowOp::SetMode { focus_id, mode });
        Ok(())
    }

    pub fn pop_mode<W: Focusable>(
        &mut self,
        handle: FocusHandle<W>,
    ) -> Result<Option<ModeId>, WindowError> {
        self.pending.push(WindowOp::PopMode { focus_id: handle.id() });
        // Plugin-visible return value reflects the captured state (stale-read);
        // the actual pop happens at drain time.
        Ok(None)
    }

    pub fn set_active_buffer(&mut self, handle: BufferHandle) {
        self.pending.push(WindowOp::SetActiveBuffer { handle });
    }

    pub fn set_active_buffer_with_selection(&mut self, handle: BufferHandle, selection: Selection) {
        self.pending.push(WindowOp::SetActiveBufferWithSelection { handle, selection });
    }

    pub fn register_listener(
        &mut self,
        event_type: TypeId,
        widget_id: WidgetId,
        widget_type: TypeId,
        listener: Arc<dyn RunnableEventListener>,
    ) {
        self.pending.push(WindowOp::RegisterListener {
            event_type,
            widget_id,
            widget_type,
            listener,
        });
    }

    pub fn unregister_listener(&mut self, event_type: TypeId, widget_id: WidgetId) {
        self.pending.push(WindowOp::UnregisterListener { event_type, widget_id });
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
        self.ctx.register_listener(event_type, self.widget_id, self.widget_type, Arc::new(wrapper));
    }
}
