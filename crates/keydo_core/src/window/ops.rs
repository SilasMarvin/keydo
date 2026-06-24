use std::any::TypeId;
use std::marker::PhantomData;
use std::sync::Arc;

use snafu::location;

use crate::buffer::BufferId;
use crate::buffer::store::BufferHandle;
use crate::buffer::store::BufferStore;
use crate::config::GlobalConfig;
use crate::dispatch::DispatchBus;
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
use crate::window::commands::WindowCommand;
use crate::window::listener::EventHandler;
use crate::window::listener::EventListenerWrapper;
use crate::window::listener::RunnableEventListener;
use crate::window::snapshot::WindowSnapshot;

/// Downcast a resolved widget to `W` and apply the reach closure, or log and
/// drop it on a type mismatch. The single place the `with_focus`/`with_render`
/// downcast lives, shared by the staged and immediate paths.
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

/// Box a typed reach closure into the type-erased form `WithWidget` carries.
/// Used by the staged path, where the widget is resolved later at apply time.
fn boxed_reach<W: 'static>(f: impl FnOnce(&mut W) + Send + 'static) -> ReachFn {
    Box::new(move |any| apply_reach(any, f))
}

/// Immediate path: resolve, downcast, and apply in one shot. A `None` widget
/// (already gone) is a silent no-op — the documented contract.
fn downcast_apply<W: 'static>(any: Option<&mut dyn std::any::Any>, f: impl FnOnce(&mut W)) {
    if let Some(any) = any {
        apply_reach(any, f);
    } else {
        tracing::debug!("reach: target widget not found");
    }
}

pub trait WindowOps: Sized {
    fn snapshot(&self) -> &WindowSnapshot;

    // Convenience getters delegating to snapshot
    fn id(&self) -> WindowId {
        self.snapshot().id
    }
    fn origin(&self) -> &OriginContext {
        &self.snapshot().origin
    }
    fn window_size(&self) -> (u16, u16) {
        self.snapshot().window_size
    }
    fn focused_widget(&self) -> &ActiveWidget {
        &self.snapshot().focused_widget
    }
    fn main_widget(&self) -> &ActiveWidget {
        &self.snapshot().main_widget
    }
    fn active_buffer_id(&self) -> Option<BufferId> {
        self.snapshot().active_buffer_id
    }

    fn add_docked_render<T: Renderable>(
        &mut self,
        widget: T,
        position: DockPosition,
        size: u16,
        priority: u8,
    ) -> RenderHandle<T>;

    fn add_docked_focus<M: crate::mode::Mode>(
        &mut self,
        widget: M::Widget,
        position: DockPosition,
        size: u16,
        priority: u8,
    ) -> FocusHandle<M::Widget>
    where
        M::Widget: Focusable;

    fn add_floating_render<T: Renderable + Floatable>(
        &mut self,
        widget: T,
        z_index: u8,
    ) -> RenderHandle<T>;

    fn add_floating_focus<M: crate::mode::Mode>(
        &mut self,
        widget: M::Widget,
        z_index: u8,
    ) -> FocusHandle<M::Widget>
    where
        M::Widget: Focusable + Floatable;

    fn set_main_focus<M: crate::mode::Mode>(&mut self, widget: M::Widget) -> FocusHandle<M::Widget>
    where
        M::Widget: Focusable;

    fn remove_widget(&mut self, widget_id: WidgetId);

    fn set_focus<W: Focusable>(&mut self, handle: FocusHandle<W>) -> Result<(), WindowError>;

    /// Imperative reach: run `f` against the focusable widget addressed by
    /// `handle`. Write-only — `f` cannot return a value. Deferred on the staged
    /// path (the `InputContext`/widget path most callers see, where `f` runs
    /// when commands are applied); immediate on `ImmediateWindowOps`. A no-op if
    /// the widget is gone or its type no longer matches `W`. Get a handle to a
    /// widget you didn't create from a snapshot's `ActiveWidget::typed::<W>()`.
    fn with_focus<W: Focusable>(
        &mut self,
        handle: FocusHandle<W>,
        f: impl FnOnce(&mut W) + Send + 'static,
    );

    /// Imperative reach against a render-only widget. See [`WindowOps::with_focus`].
    fn with_render<W: Renderable>(
        &mut self,
        handle: RenderHandle<W>,
        f: impl FnOnce(&mut W) + Send + 'static,
    );

    fn push_mode<W: Focusable>(
        &mut self,
        handle: FocusHandle<W>,
        mode: ModeId,
    ) -> Result<(), WindowError>;

    fn set_mode<W: Focusable>(
        &mut self,
        handle: FocusHandle<W>,
        mode: ModeId,
    ) -> Result<(), WindowError>;

    fn pop_mode<W: Focusable>(
        &mut self,
        handle: FocusHandle<W>,
    ) -> Result<Option<ModeId>, WindowError>;

    fn set_active_buffer(&mut self, handle: BufferHandle);

    fn set_active_buffer_with_selection(&mut self, handle: BufferHandle, selection: Selection);

    fn on<E: KeydoEvent>(&mut self) -> WindowEventBinder<'_, Self, E> {
        WindowEventBinder { ops: self, _marker: PhantomData }
    }

    fn register_listener(
        &mut self,
        event_type: TypeId,
        widget_id: WidgetId,
        widget_type: TypeId,
        listener: Box<dyn RunnableEventListener>,
    );

    fn unregister_listener(&mut self, event_type: TypeId, widget_id: WidgetId);

    fn off<E: KeydoEvent>(&mut self, widget_id: WidgetId) {
        self.unregister_listener(TypeId::of::<E>(), widget_id);
    }
}

pub struct ImmediateWindowOps<'a> {
    window: &'a mut Window,
    buffers: Arc<BufferStore>,
    config: &'a GlobalConfig,
    dispatch: DispatchBus,
    snapshot: WindowSnapshot,
}

impl<'a> ImmediateWindowOps<'a> {
    pub fn new(
        window: &'a mut Window,
        buffers: Arc<BufferStore>,
        config: &'a GlobalConfig,
        dispatch: DispatchBus,
        pending_keys: PendingKeysSnapshot,
    ) -> Self {
        let snapshot = WindowSnapshot::new(window, pending_keys);
        Self { window, buffers, config, dispatch, snapshot }
    }
}

impl WindowOps for ImmediateWindowOps<'_> {
    fn snapshot(&self) -> &WindowSnapshot {
        &self.snapshot
    }

    fn add_docked_render<T: Renderable>(
        &mut self,
        widget: T,
        position: DockPosition,
        size: u16,
        priority: u8,
    ) -> RenderHandle<T> {
        let widget_id = rand::random();
        let entry = RenderEntry::new(Box::new(widget));
        self.window.add_docked_widget_with_id(
            widget_id,
            crate::tui::widget::DockedEntry::Render(entry),
            position,
            size,
            priority,
        );
        RenderHandle::new(widget_id)
    }

    fn add_docked_focus<M: crate::mode::Mode>(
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
        let mode = crate::mode::ModeId::new(M::ID);
        let entry = FocusEntry::new(Box::new(widget), mode);
        let focus_id = FocusId::new(widget_id);
        self.window.add_docked_widget_with_id(
            widget_id,
            crate::tui::widget::DockedEntry::Focus(entry),
            position,
            size,
            priority,
        );
        FocusHandle::new(focus_id)
    }

    fn add_floating_render<T: Renderable + Floatable>(
        &mut self,
        widget: T,
        z_index: u8,
    ) -> RenderHandle<T> {
        let widget_id = rand::random();
        let entry = FloatingRenderEntry::new(Box::new(widget));
        self.window.add_floating_widget_with_id(widget_id, entry.into(), z_index);
        RenderHandle::new(widget_id)
    }

    fn add_floating_focus<M: crate::mode::Mode>(
        &mut self,
        widget: M::Widget,
        z_index: u8,
    ) -> FocusHandle<M::Widget>
    where
        M::Widget: Focusable + Floatable,
    {
        let widget_id = rand::random();
        let mode = crate::mode::ModeId::new(M::ID);
        let entry = FloatingFocusEntry::new(Box::new(widget), mode);
        self.window.add_floating_widget_with_id(widget_id, entry.into(), z_index);
        FocusHandle::new(FocusId::new(widget_id))
    }

    fn set_main_focus<M: crate::mode::Mode>(&mut self, widget: M::Widget) -> FocusHandle<M::Widget>
    where
        M::Widget: Focusable,
    {
        let widget_id = rand::random();
        let mode = crate::mode::ModeId::new(M::ID);
        let entry = FocusEntry::new(Box::new(widget), mode);
        let focus_id = FocusId::new(widget_id);
        self.window.set_main_widget(focus_id, entry);
        FocusHandle::new(focus_id)
    }

    fn remove_widget(&mut self, widget_id: WidgetId) {
        self.window.remove_widget(widget_id);
    }

    fn set_focus<W: Focusable>(&mut self, handle: FocusHandle<W>) -> Result<(), WindowError> {
        self.window.set_focus(handle)
    }

    fn with_focus<W: Focusable>(
        &mut self,
        handle: FocusHandle<W>,
        f: impl FnOnce(&mut W) + Send + 'static,
    ) {
        downcast_apply(self.window.widget_any_mut(handle.id().widget_id()), f);
    }

    fn with_render<W: Renderable>(
        &mut self,
        handle: RenderHandle<W>,
        f: impl FnOnce(&mut W) + Send + 'static,
    ) {
        downcast_apply(self.window.widget_any_mut(handle.id()), f);
    }

    fn push_mode<W: Focusable>(
        &mut self,
        handle: FocusHandle<W>,
        mode: ModeId,
    ) -> Result<(), WindowError> {
        self.window.push_mode(handle, mode)
    }

    fn set_mode<W: Focusable>(
        &mut self,
        handle: FocusHandle<W>,
        mode: ModeId,
    ) -> Result<(), WindowError> {
        self.window.set_mode(handle, mode)
    }

    fn pop_mode<W: Focusable>(
        &mut self,
        handle: FocusHandle<W>,
    ) -> Result<Option<ModeId>, WindowError> {
        self.window.pop_mode(handle)
    }

    fn set_active_buffer(&mut self, handle: BufferHandle) {
        let buffer_id = handle.id();
        if let Some(buffer) = self.buffers.get(buffer_id) {
            if let Err(e) =
                self.window.set_active_buffer(buffer, handle, &self.dispatch, self.config)
            {
                tracing::error!("Error setting active buffer on window: {e:?}");
            }
        }
    }

    fn set_active_buffer_with_selection(&mut self, handle: BufferHandle, selection: Selection) {
        let buffer_id = handle.id();
        if let Some(buffer) = self.buffers.get(buffer_id) {
            if let Err(e) = self.window.set_active_buffer_with_selection(
                buffer,
                handle,
                selection,
                &self.dispatch,
                self.config,
            ) {
                tracing::error!("Error setting active buffer with selection on window: {e:?}");
            }
        }
    }

    fn register_listener(
        &mut self,
        event_type: TypeId,
        widget_id: WidgetId,
        widget_type: TypeId,
        listener: Box<dyn RunnableEventListener>,
    ) {
        self.window.register_listener(event_type, widget_id, widget_type, listener);
    }

    fn unregister_listener(&mut self, event_type: TypeId, widget_id: WidgetId) {
        self.window.unregister_listener(event_type, widget_id);
    }
}

pub struct StagedWindowOps<'a> {
    snapshot: &'a mut WindowSnapshot,
    commands: &'a mut Vec<WindowCommand>,
}

impl<'a> StagedWindowOps<'a> {
    // TODO: The snapshot can drift from staged commands (e.g., removing focused widgets). We
    // should centralize snapshot mutation or apply staged commands eagerly to avoid stale state.
    pub fn new(snapshot: &'a mut WindowSnapshot, commands: &'a mut Vec<WindowCommand>) -> Self {
        Self { snapshot, commands }
    }

    fn stage_with_id(&mut self, widget_id: WidgetId, command: WindowCommand) -> WidgetId {
        self.commands.push(command);
        widget_id
    }
}

impl WindowOps for StagedWindowOps<'_> {
    fn snapshot(&self) -> &WindowSnapshot {
        self.snapshot
    }

    fn add_docked_render<T: Renderable>(
        &mut self,
        widget: T,
        position: DockPosition,
        size: u16,
        priority: u8,
    ) -> RenderHandle<T> {
        let widget_id = rand::random();
        let entry = RenderEntry::new(Box::new(widget));
        RenderHandle::new(self.stage_with_id(
            widget_id,
            WindowCommand::AddDockedRender { widget_id, widget: entry, position, size, priority },
        ))
    }

    fn add_docked_focus<M: crate::mode::Mode>(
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
        let mode = crate::mode::ModeId::new(M::ID);
        let entry = FocusEntry::new(Box::new(widget), mode);
        let focus_id = FocusId::new(widget_id);
        self.snapshot.insert_mode(focus_id, entry.modes.current());
        self.stage_with_id(
            widget_id,
            WindowCommand::AddDockedFocus { focus_id, widget: entry, position, size, priority },
        );
        FocusHandle::new(focus_id)
    }

    fn add_floating_render<T: Renderable + Floatable>(
        &mut self,
        widget: T,
        z_index: u8,
    ) -> RenderHandle<T> {
        let widget_id = rand::random();
        let entry = FloatingRenderEntry::new(Box::new(widget));
        RenderHandle::new(self.stage_with_id(
            widget_id,
            WindowCommand::AddFloatingRender { widget_id, widget: entry, z_index },
        ))
    }

    fn add_floating_focus<M: crate::mode::Mode>(
        &mut self,
        widget: M::Widget,
        z_index: u8,
    ) -> FocusHandle<M::Widget>
    where
        M::Widget: Focusable + Floatable,
    {
        let widget_id = rand::random();
        let mode = crate::mode::ModeId::new(M::ID);
        let entry = FloatingFocusEntry::new(Box::new(widget), mode);
        let focus_id = FocusId::new(widget_id);
        self.snapshot.insert_mode(focus_id, entry.modes.current());
        self.stage_with_id(
            widget_id,
            WindowCommand::AddFloatingFocus { focus_id, widget: entry, z_index },
        );
        FocusHandle::new(focus_id)
    }

    fn set_main_focus<M: crate::mode::Mode>(&mut self, widget: M::Widget) -> FocusHandle<M::Widget>
    where
        M::Widget: Focusable,
    {
        let widget_id = rand::random();
        let mode = crate::mode::ModeId::new(M::ID);
        let entry = FocusEntry::new(Box::new(widget), mode);
        let focus_id = FocusId::new(widget_id);
        self.snapshot.insert_mode(focus_id, entry.modes.current());
        self.stage_with_id(widget_id, WindowCommand::SetMain { focus_id, widget: entry });
        FocusHandle::new(focus_id)
    }

    fn remove_widget(&mut self, widget_id: WidgetId) {
        self.commands.push(WindowCommand::RemoveWidget { widget_id });
        self.snapshot.remove_mode(FocusId::new(widget_id));
    }

    fn with_focus<W: Focusable>(
        &mut self,
        handle: FocusHandle<W>,
        f: impl FnOnce(&mut W) + Send + 'static,
    ) {
        self.commands.push(WindowCommand::WithWidget {
            widget_id: handle.id().widget_id(),
            f: boxed_reach(f),
        });
    }

    fn with_render<W: Renderable>(
        &mut self,
        handle: RenderHandle<W>,
        f: impl FnOnce(&mut W) + Send + 'static,
    ) {
        self.commands.push(WindowCommand::WithWidget { widget_id: handle.id(), f: boxed_reach(f) });
    }

    fn set_focus<W: Focusable>(&mut self, handle: FocusHandle<W>) -> Result<(), WindowError> {
        let focus_id = handle.id();
        let mode = self.snapshot.mode_for(focus_id).unwrap_or_else(|| {
            tracing::error!("snapshot: missing mode for focus id {focus_id:?}");
            self.snapshot.focused_widget.mode
        });
        self.snapshot.focused_widget =
            ActiveWidget { id: focus_id, widget_type: TypeId::of::<W>(), mode };
        self.commands.push(WindowCommand::SetFocus { focus_id: handle.id() });
        Ok(())
    }

    fn push_mode<W: Focusable>(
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
        if !self.snapshot.push_mode(focus_id, mode) {
            return Err(WindowError::MissingFocusWidget {
                location: location!(),
                widget_id: focus_id.widget_id(),
            });
        }
        self.commands.push(WindowCommand::PushMode { focus_id, widget_type: expected, mode });
        Ok(())
    }

    fn set_mode<W: Focusable>(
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
        if !self.snapshot.set_mode(focus_id, mode) {
            return Err(WindowError::MissingFocusWidget {
                location: location!(),
                widget_id: focus_id.widget_id(),
            });
        }
        self.commands.push(WindowCommand::SetMode { focus_id, widget_type: expected, mode });
        Ok(())
    }

    fn pop_mode<W: Focusable>(
        &mut self,
        handle: FocusHandle<W>,
    ) -> Result<Option<ModeId>, WindowError> {
        let focus_id = handle.id();
        let expected = handle.widget_type_id();
        let Some(popped) = self.snapshot.pop_mode(focus_id) else {
            return Err(WindowError::MissingFocusWidget {
                location: location!(),
                widget_id: focus_id.widget_id(),
            });
        };
        self.commands.push(WindowCommand::PopMode { focus_id, widget_type: expected });
        Ok(popped)
    }

    fn set_active_buffer(&mut self, handle: BufferHandle) {
        self.snapshot.active_buffer_id = Some(handle.id());
        self.commands.push(WindowCommand::SetActiveBuffer { handle });
    }

    fn set_active_buffer_with_selection(&mut self, handle: BufferHandle, selection: Selection) {
        self.snapshot.active_buffer_id = Some(handle.id());
        self.commands.push(WindowCommand::SetActiveBufferWithSelection { handle, selection });
    }

    fn register_listener(
        &mut self,
        event_type: TypeId,
        widget_id: WidgetId,
        widget_type: TypeId,
        listener: Box<dyn RunnableEventListener>,
    ) {
        self.commands.push(WindowCommand::RegisterListener {
            event_type,
            widget_id,
            widget_type,
            listener,
        });
    }

    fn unregister_listener(&mut self, event_type: TypeId, widget_id: WidgetId) {
        self.commands.push(WindowCommand::UnregisterListener { event_type, widget_id });
    }
}

pub struct WindowEventBinder<'ops, O: WindowOps, E: KeydoEvent> {
    ops: &'ops mut O,
    _marker: PhantomData<E>,
}

impl<'ops, O: WindowOps, E: KeydoEvent> WindowEventBinder<'ops, O, E> {
    pub fn target_render<W: Renderable>(
        self,
        handle: RenderHandle<W>,
    ) -> WindowEventBinderWithTarget<'ops, O, E, W> {
        WindowEventBinderWithTarget {
            ops: self.ops,
            widget_id: handle.id(),
            widget_type: handle.widget_type_id(),
            _marker: PhantomData,
        }
    }

    pub fn target_focus<W: Focusable>(
        self,
        handle: FocusHandle<W>,
    ) -> WindowEventBinderWithTarget<'ops, O, E, W> {
        WindowEventBinderWithTarget {
            ops: self.ops,
            widget_id: handle.id().widget_id(),
            widget_type: handle.widget_type_id(),
            _marker: PhantomData,
        }
    }

    /// Wire an event listener for a widget by its raw widget ID.
    /// Use this when you have a `WidgetId` (u64) rather than a `FocusHandle<W>`.
    pub fn target_focus_raw<W: Focusable>(
        self,
        widget_id: u64,
    ) -> WindowEventBinderWithTarget<'ops, O, E, W> {
        WindowEventBinderWithTarget {
            ops: self.ops,
            widget_id,
            widget_type: TypeId::of::<W>(),
            _marker: PhantomData,
        }
    }
}

pub struct WindowEventBinderWithTarget<'ops, O: WindowOps, E: KeydoEvent, W: Send + Sync + 'static>
{
    ops: &'ops mut O,
    widget_id: WidgetId,
    widget_type: TypeId,
    _marker: PhantomData<(E, W)>,
}

impl<'ops, O: WindowOps, E: KeydoEvent, W: Send + Sync + 'static>
    WindowEventBinderWithTarget<'ops, O, E, W>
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
        self.ops.register_listener(event_type, self.widget_id, self.widget_type, Box::new(wrapper));
    }
}
