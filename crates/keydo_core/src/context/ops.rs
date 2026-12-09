//! A windowed call's writes to its window. Each is queued and applied in order once the action,
//! event delivery or settle pass the call belongs to ends, except the extension bag, written at
//! once.

use std::any::TypeId;
use std::marker::PhantomData;

use parking_lot::RwLockWriteGuard;

use super::CtxMut;
use super::Effects;
use super::Global;
use super::InWindow;
use super::Windowed;
use crate::attachment::Attached;
use crate::attachment::Attachment;
use crate::attachment::AttachmentHandle;
use crate::attachment::AttachmentId;
use crate::attachment::Lifetime;
use crate::buffer::store::BufferHandle;
use crate::event::KeydoEvent;
use crate::extensions::Extensions;
use crate::mode::Mode;
use crate::mode::ModeId;
use crate::selection::Selection;
use crate::tui::widget::DockPosition;
use crate::tui::widget::Floatable;
use crate::tui::widget::FloatingFocusEntry;
use crate::tui::widget::FloatingRenderOnlyEntry;
use crate::tui::widget::FocusEntry;
use crate::tui::widget::Focusable;
use crate::tui::widget::RenderOnly;
use crate::tui::widget::RenderOnlyEntry;
use crate::tui::widget::Renderable;
use crate::tui::widget::WidgetId;
use crate::window::FocusId;
use crate::window::ReachFn;
use crate::window::WindowId;
use crate::window::WindowOp;
use crate::window::handle::ActiveHandle;
use crate::window::handle::Handle;
use crate::window::listener::EventHandler;
use crate::window::listener::EventListenerWrapper;

/// Runs a typed reach closure on a widget resolved by id, or logs and drops it on a type mismatch.
fn boxed_reach<W: 'static>(f: impl FnOnce(&mut W) + Send + 'static) -> ReachFn {
    Box::new(move |any| match any.downcast_mut::<W>() {
        Some(widget) => f(widget),
        None => {
            tracing::debug!(expected = std::any::type_name::<W>(), "reach: not the expected type")
        }
    })
}

impl<'a, S: Windowed> CtxMut<'a, S> {
    fn queue(&mut self, op: WindowOp) {
        let id = self.ctx.window().id;
        self.effects.pending.push((id, op));
    }

    /// The same call, for its window only. The widget it was for is out of its slot, so it reads
    /// itself as absent.
    pub fn in_window_mut(&mut self) -> CtxMut<'_, InWindow> {
        CtxMut { ctx: self.ctx.in_window(), effects: self.effects }
    }

    /// The same call, for the runtime only: what a helper shared with windowless handlers takes.
    pub fn global_mut(&mut self) -> CtxMut<'_, Global> {
        CtxMut { ctx: self.ctx.global(), effects: self.effects }
    }

    /// This window's plugin state to write; lands at once. `None`, logged, while anyone else
    /// holds it.
    pub fn write_extensions(&mut self) -> Option<RwLockWriteGuard<'_, Extensions>> {
        self.ctx.window().write_extensions()
    }

    pub fn add_docked_render_only<W: Renderable<Mount = RenderOnly>>(
        &mut self,
        widget: W,
        position: DockPosition,
        size: u16,
        priority: u8,
    ) -> Handle<W> {
        let widget_id = WidgetId::fresh();
        let widget = RenderOnlyEntry::new(widget);
        self.queue(WindowOp::AddDockedRenderOnly { widget_id, widget, position, size, priority });
        Handle::new(widget_id)
    }

    pub fn add_docked_focus<M: Mode>(
        &mut self,
        widget: M::Widget,
        position: DockPosition,
        size: u16,
        priority: u8,
    ) -> Handle<M::Widget> {
        let focus_id = FocusId::new(WidgetId::fresh());
        let widget = FocusEntry::new::<M>(widget);
        self.queue(WindowOp::AddDockedFocus { focus_id, widget, position, size, priority });
        Handle::new(focus_id.widget_id())
    }

    pub fn add_floating_render_only<W: Floatable<Mount = RenderOnly>>(
        &mut self,
        widget: W,
        z_index: u8,
    ) -> Handle<W> {
        let widget_id = WidgetId::fresh();
        let widget = FloatingRenderOnlyEntry::new(widget);
        self.queue(WindowOp::AddFloatingRenderOnly { widget_id, widget, z_index });
        Handle::new(widget_id)
    }

    pub fn add_floating_focus<M: Mode>(
        &mut self,
        widget: M::Widget,
        z_index: u8,
    ) -> Handle<M::Widget>
    where
        M::Widget: Floatable,
    {
        let focus_id = FocusId::new(WidgetId::fresh());
        let widget = FloatingFocusEntry::new::<M>(widget);
        self.queue(WindowOp::AddFloatingFocus { focus_id, widget, z_index });
        Handle::new(focus_id.widget_id())
    }

    /// Replaces the main widget with `widget`, in mode `M`.
    pub fn set_main_focus<M: Mode>(&mut self, widget: M::Widget) -> Handle<M::Widget> {
        let focus_id = FocusId::new(WidgetId::fresh());
        let widget = FocusEntry::new::<M>(widget);
        self.queue(WindowOp::SetMain { focus_id, widget });
        Handle::new(focus_id.widget_id())
    }

    /// Attaches `attachment` to `host` for `lifetime`, unless by then `host` is gone, a mode-bound
    /// `lifetime` has ended, or `host` is itself attached and this takes keys or is mode-bound. Its
    /// bindings lie over `host`'s and any attached before it.
    pub fn attach<A: Attachment>(
        &mut self,
        host: ActiveHandle<A::Widget>,
        attachment: A,
        lifetime: Lifetime,
    ) -> AttachmentHandle<A> {
        let id = AttachmentId::next();
        let host_id = FocusId::new(host.handle.id());
        let attached = Attached::state(id, host_id, host.mode, lifetime, attachment);
        self.queue(WindowOp::Attach { attached });
        AttachmentHandle::new(id)
    }

    /// Mounts `widget` over `host` for `lifetime`, on the terms of [`Self::attach`]. Its bindings
    /// in `M` lie over `host`'s; it never takes focus, and comes down as it comes off. The handle
    /// carries mode `M`, so a widget can be attached to it in turn.
    pub fn attach_floating_focus<M: Mode, H: Focusable>(
        &mut self,
        host: ActiveHandle<H>,
        widget: M::Widget,
        z_index: u8,
        lifetime: Lifetime,
    ) -> ActiveHandle<M::Widget>
    where
        M::Widget: Floatable,
    {
        let widget_id = WidgetId::fresh();
        let entry = FloatingFocusEntry::new::<M>(widget);
        let host_id = FocusId::new(host.handle.id());
        let attached = Attached::floating(host_id, host.mode, lifetime, widget_id);
        self.queue(WindowOp::AttachFloating { attached, widget: entry.into(), z_index });
        ActiveHandle::new(Handle::new(widget_id), ModeId::new(M::ID))
    }

    /// Mounts `widget`, which takes no keys, over `host` for `lifetime`, on the terms of
    /// [`Self::attach`]. It comes down as it comes off. Attached to a floating widget, it is
    /// placed just above that one whatever the z-indexes.
    pub fn attach_floating_render_only<W: Floatable<Mount = RenderOnly>, H: Focusable>(
        &mut self,
        host: ActiveHandle<H>,
        widget: W,
        z_index: u8,
        lifetime: Lifetime,
    ) -> Handle<W> {
        let widget_id = WidgetId::fresh();
        let entry = FloatingRenderOnlyEntry::new(widget);
        let host_id = FocusId::new(host.handle.id());
        let attached = Attached::floating(host_id, host.mode, lifetime, widget_id);
        self.queue(WindowOp::AttachFloating { attached, widget: entry.into(), z_index });
        Handle::new(widget_id)
    }

    /// Takes the attachment `handle` names off its widget.
    pub fn detach<A: Attachment>(&mut self, handle: AttachmentHandle<A>) {
        self.queue(WindowOp::Detach { id: handle.id() });
    }

    /// Runs `f` on the attachment `handle` names when the op applies; dropped if it is off.
    pub fn with_attachment<A: Attachment>(
        &mut self,
        handle: AttachmentHandle<A>,
        f: impl FnOnce(&mut A) + Send + 'static,
    ) {
        self.queue(WindowOp::WithAttachment { id: handle.id(), f: boxed_reach(f) });
    }

    /// Takes `widget` out of the window; the main widget's removal closes the window.
    pub fn remove_widget(&mut self, widget: impl Into<WidgetId>) {
        self.queue(WindowOp::RemoveWidget { widget_id: widget.into() });
    }

    /// Runs `f` on the widget `handle` names when the op applies; dropped if it has been
    /// removed.
    pub fn reach<W: Renderable>(
        &mut self,
        handle: Handle<W>,
        f: impl FnOnce(&mut W) + Send + 'static,
    ) {
        self.queue(WindowOp::WithWidget { widget_id: handle.id(), f: boxed_reach(f) });
    }

    /// A widget gone by then is logged and skipped.
    pub fn set_focus<W: Focusable>(&mut self, handle: Handle<W>) {
        self.queue(WindowOp::SetFocus { focus_id: FocusId::new(handle.id()) });
    }

    /// Replaces the widget's mode stack with `M`. A widget gone by then is logged and skipped.
    pub fn set_mode<M: Mode>(&mut self, handle: Handle<M::Widget>) {
        let focus_id = FocusId::new(handle.id());
        self.queue(WindowOp::SetMode { focus_id, mode: ModeId::new(M::ID) });
    }

    /// A widget gone by then is logged and skipped.
    pub fn push_mode<M: Mode>(&mut self, handle: Handle<M::Widget>) {
        let focus_id = FocusId::new(handle.id());
        self.queue(WindowOp::PushMode { focus_id, mode: ModeId::new(M::ID) });
    }

    /// Popping the last mode, or a widget gone by then, is logged and skipped.
    pub fn pop_mode<W: Focusable>(&mut self, handle: Handle<W>) {
        self.queue(WindowOp::PopMode { focus_id: FocusId::new(handle.id()) });
    }

    /// Shows `handle`'s buffer in a fresh main editor.
    pub fn set_active_buffer(&mut self, handle: BufferHandle) {
        self.queue(WindowOp::SetActiveBuffer { handle });
    }

    /// Shows `handle`'s buffer in a fresh main editor with `selection`.
    pub fn set_active_buffer_with_selection(&mut self, handle: BufferHandle, selection: Selection) {
        self.queue(WindowOp::SetActiveBufferWithSelection { handle, selection });
    }

    /// Registers a widget's listener for `E`; see [`On::target`].
    pub fn on<E: KeydoEvent>(&mut self) -> On<'_, E> {
        On { window: self.ctx.window().id, effects: self.effects, _event: PhantomData }
    }

    /// Drops every listener `widget` registered for `E`.
    pub fn off<E: KeydoEvent>(&mut self, widget: impl Into<WidgetId>) {
        let widget_id = widget.into();
        self.queue(WindowOp::UnregisterListener { event_type: TypeId::of::<E>(), widget_id });
    }
}

/// A listener being registered for `E`; it borrows the call's queue only.
#[must_use = "a listener is registered only by `.target(..).call(..)`"]
pub struct On<'c, E> {
    window: WindowId,
    effects: &'c mut Effects,
    _event: PhantomData<E>,
}

impl<'c, E: KeydoEvent> On<'c, E> {
    /// The widget the listener runs on.
    pub fn target<W: Renderable>(self, handle: Handle<W>) -> OnTarget<'c, E, W> {
        OnTarget { on: self, handle }
    }
}

/// A listener for `E` on a widget of type `W`, waiting for its handler.
#[must_use = "a listener is registered only by `.call(..)`"]
pub struct OnTarget<'c, E, W> {
    on: On<'c, E>,
    handle: Handle<W>,
}

impl<E: KeydoEvent, W: Renderable> OnTarget<'_, E, W> {
    /// Registers `handler`. A widget's listener runs with its widget's scope, whatever `E`'s.
    pub fn call<H, M>(self, handler: H)
    where
        M: Send + Sync + 'static,
        H: EventHandler<E, W, M>,
    {
        let listener =
            EventListenerWrapper::<E, W, M> { _types: PhantomData, listener: Box::new(handler) };
        let op = WindowOp::RegisterListener {
            event_type: TypeId::of::<E>(),
            widget_id: self.handle.id(),
            listener: Box::new(listener),
        };
        self.on.effects.pending.push((self.on.window, op));
    }
}
