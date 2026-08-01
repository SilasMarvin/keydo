use std::any::TypeId;
use std::marker::PhantomData;
use std::sync::Arc;

use ahash::AHashMap;
use ahash::RandomState;
use indexmap::IndexMap;
use nonempty::NonEmpty;
use parking_lot::RwLock;
use ratatui::layout::Constraint;
use ratatui::layout::Direction;
use ratatui::layout::Layout;
use ratatui::layout::Position;
use ratatui::layout::Rect;
use ratatui::widgets::Clear;
use ratatui::widgets::Widget;
use snafu::Location;
use snafu::ResultExt;
use snafu::Snafu;
use snafu::ensure;
use snafu::location;

use crate::buffer;
use crate::buffer::BufferId;
use crate::buffer::events::FocusedBuffer;
use crate::buffer::events::UnfocusedBuffer;
use crate::buffer::store::BufferHandle;
use crate::buffer::store::BufferStore;
use crate::config::GlobalConfig;
use crate::context::ExecutionContextFactory;
use crate::dispatch::DispatchBus;
use crate::dispatch::DispatchMessage;
use crate::dispatch::DispatchSink;
use crate::event::Event;
use crate::event::KeydoEvent;
use crate::extensions::Extensible;
use crate::extensions::Extensions;
use crate::mode::ModeId;
use crate::mode::mode_registry;
use crate::runtime::GlobalRuntime;
use crate::server::ServerSnapshot;
use crate::term::TerminalEvent;
use crate::term::TerminalInput;
use crate::tui::widget::DockPosition;
use crate::tui::widget::DockedEntry;
use crate::tui::widget::DockedWidget;
use crate::tui::widget::FloatingEntry;
use crate::tui::widget::FloatingWidget;
use crate::tui::widget::FocusEntry;
use crate::tui::widget::FocusEntryMut;
use crate::tui::widget::FocusEntryRef;
use crate::tui::widget::Focusable;
use crate::tui::widget::RenderContext;
use crate::tui::widget::RenderEnv;
use crate::tui::widget::WidgetId;
use crate::tui::widget::editor::Editor;
use crate::window::CursorRenderInfo;
use crate::window::PrimaryCursor;
use crate::window::WindowOp;
use crate::window::listener::EventListenerError;
use crate::window::listener::RunnableEventListener;
use crate::workspace::WorkspaceSnapshot;

pub type WindowId = u64;

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct OriginContext {
    pub window_id: WindowId,
    pub active_widget: Option<ActiveWidget>,
}

impl OriginContext {
    pub fn new(window_id: WindowId, active_widget: Option<ActiveWidget>) -> Self {
        Self { window_id, active_widget }
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub struct FocusId(WidgetId);

impl FocusId {
    pub(crate) fn new(widget_id: WidgetId) -> Self {
        Self(widget_id)
    }

    pub fn widget_id(self) -> WidgetId {
        self.0
    }
}

#[derive(Debug, Snafu)]
#[snafu(visibility(pub))]
pub enum WindowError {
    #[snafu(display("Cannot focus missing widget {widget_id:?}"))]
    MissingFocusWidget {
        #[snafu(implicit)]
        location: Location,
        widget_id: WidgetId,
    },

    #[snafu(display(
        "Widget {widget_id:?} has wrong type for mode {mode}: expected {expected:?}, got {actual:?}"
    ))]
    WrongWidgetType {
        #[snafu(implicit)]
        location: Location,
        widget_id: WidgetId,
        mode: &'static str,
        expected: TypeId,
        actual: TypeId,
    },

    #[snafu(display("Unknown mode id {mode}"))]
    UnknownModeId {
        #[snafu(implicit)]
        location: Location,
        mode: ModeId,
    },

    #[snafu(display(
        "Mode {mode} is registered for widget type {actual_widget:?}, expected {expected_widget:?}"
    ))]
    IncompatibleModeWidget {
        #[snafu(implicit)]
        location: Location,
        mode: ModeId,
        expected_widget: TypeId,
        actual_widget: TypeId,
    },

    #[snafu(display("Widget {widget_id:?} not found for pushing mode {mode}"))]
    MissingWidgetForMode {
        #[snafu(implicit)]
        location: Location,
        widget_id: WidgetId,
        mode: &'static str,
    },
}

#[derive(Debug, Snafu)]
#[snafu(visibility(pub))]
pub enum WindowCommandError {
    #[snafu(display("Failed to set active buffer {buffer_id:?}"))]
    SetActiveBuffer {
        #[snafu(implicit)]
        location: Location,
        buffer_id: BufferId,
        source: WindowError,
    },

    #[snafu(display("Failed to apply mode transition"))]
    ModeTransition {
        #[snafu(implicit)]
        location: Location,
        source: WindowError,
    },
}

#[derive(Debug, Snafu)]
#[snafu(visibility(pub))]
pub enum WindowEventDispatchError {
    #[snafu(display("Widget event listener failed"))]
    Listener { source: EventListenerError },

    #[snafu(display("Window command application failed"))]
    ApplyCommands { source: WindowCommandError },
}

pub struct WindowOpened;
impl KeydoEvent for WindowOpened {
    type Payload = WindowId;
}

pub struct RenderHandle<T: crate::tui::widget::Renderable> {
    id: WidgetId,
    _marker: PhantomData<T>,
}

// `Debug`/`PartialEq`/`Eq`/`Hash` are hand-written rather than derived: a derive
// would bound them on `T` because of the `PhantomData`, so a handle to a widget
// that isn't itself `PartialEq` would not compare — even though the identity is
// just the id. Same reason `Clone` is hand-written, see:
// https://users.rust-lang.org/t/how-to-copy-phantomdata-of-un-clone-able-types/82229
impl<T: crate::tui::widget::Renderable> Clone for RenderHandle<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T: crate::tui::widget::Renderable> Copy for RenderHandle<T> {}

impl<T: crate::tui::widget::Renderable> std::fmt::Debug for RenderHandle<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("RenderHandle").field(&self.id).finish()
    }
}

impl<T: crate::tui::widget::Renderable> PartialEq for RenderHandle<T> {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

impl<T: crate::tui::widget::Renderable> Eq for RenderHandle<T> {}

impl<T: crate::tui::widget::Renderable> std::hash::Hash for RenderHandle<T> {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.id.hash(state);
    }
}

impl<T: crate::tui::widget::Renderable> RenderHandle<T> {
    pub fn new(id: WidgetId) -> Self {
        Self { id, _marker: PhantomData }
    }

    pub fn id(&self) -> WidgetId {
        self.id
    }

    pub fn widget_type_id(&self) -> TypeId {
        TypeId::of::<T>()
    }
}

pub struct FocusHandle<T: Focusable> {
    id: FocusId,
    _marker: PhantomData<T>,
}

// Hand-written for the same reason as `RenderHandle`'s: identity is the id, not
// `T`, so these must not pick up a `T` bound from the `PhantomData`.
impl<T: Focusable> Clone for FocusHandle<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T: Focusable> Copy for FocusHandle<T> {}

impl<T: Focusable> std::fmt::Debug for FocusHandle<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("FocusHandle").field(&self.id).finish()
    }
}

impl<T: Focusable> PartialEq for FocusHandle<T> {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

impl<T: Focusable> Eq for FocusHandle<T> {}

impl<T: Focusable> std::hash::Hash for FocusHandle<T> {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.id.hash(state);
    }
}

impl<T: Focusable> FocusHandle<T> {
    pub(crate) fn new(id: FocusId) -> Self {
        Self { id, _marker: PhantomData }
    }

    pub fn id(&self) -> FocusId {
        self.id
    }

    pub fn widget_type_id(&self) -> TypeId {
        TypeId::of::<T>()
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct ActiveWidget {
    pub id: FocusId,
    pub widget_type: TypeId,
    pub mode: ModeId,
}

/// Placeholder mode reported for a widget identity that could not be resolved.
/// Only reachable from a logged error path; never registered.
const DETACHED_MODE: ModeId = ModeId::new("<unresolved>");

impl ActiveWidget {
    pub fn new(id: FocusId, widget_type: TypeId, mode: ModeId) -> Self {
        Self { id, widget_type, mode }
    }

    /// Returns a typed handle to this widget if it is of type `W`. This lets
    /// widget action handlers obtain a `FocusHandle` for their own widget
    pub fn typed<W: Focusable>(&self) -> Option<ActiveHandle<W>> {
        (self.widget_type == TypeId::of::<W>())
            .then(|| ActiveHandle { handle: FocusHandle::new(self.id), mode: self.mode })
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct ActiveHandle<T: Focusable> {
    pub handle: FocusHandle<T>,
    pub mode: ModeId,
}

/// Listeners are `Arc`-held so a dispatch can clone the handles for one event
/// type out of the map and then take `&mut Window` to detach each target,
/// without keeping a borrow on `self.listeners` across the loop.
type EventListeners = AHashMap<TypeId, Vec<(WidgetId, TypeId, Arc<dyn RunnableEventListener>)>>;

pub struct Window {
    pub id: WindowId,
    pub origin: OriginContext,
    pub width: u16,
    pub height: u16,
    // TODO: Remove active_buffer_id and only keep active_buffer_handle
    pub active_buffer_id: Option<BufferId>,
    active_buffer_handle: Option<BufferHandle>,
    pub listeners: EventListeners,
    // Widget slots are `Some` except for the one widget currently being rendered
    // or handling an event: that one is *detached* (lifted out, leaving `None`)
    // for the duration of its own `&mut` call, so a `&Window` handed to the
    // render/execution context can scan every *other* widget via
    // `read_focus`/`iter_focus`/`main_ref` without aliasing it. See
    // `window/detach.rs`.
    pub docked_widgets: IndexMap<WidgetId, Option<DockedWidget>, RandomState>,
    pub floating_widgets: IndexMap<WidgetId, Option<FloatingWidget>, RandomState>,
    pub main_widget: (FocusId, Option<FocusEntry>),
    /// Identity of the currently-detached widget, or `None` when nothing is out
    /// (and always `None` for a detached render-only widget, which has no focus
    /// identity). Set by [`Window::take_widget`], cleared by
    /// [`Window::restore_widget`]. Lets [`Self::focused_widget`] and
    /// [`Self::main_widget_info`] answer correctly while a slot is empty, so the
    /// detach hole never has to be threaded through the context layers.
    pub(crate) detached: Option<ActiveWidget>,
    focus_stack: NonEmpty<FocusId>,
    pub widget_rects: IndexMap<WidgetId, Rect, RandomState>,
    dispatch_sink: Arc<dyn DispatchSink>,
    /// Per-window plugin state, keyed by type (the natural scope for window-local
    /// data like the jumplist). See [`Extensions`].
    extensions: Extensions,
}

impl Extensible for Window {
    fn extensions(&self) -> &Extensions {
        &self.extensions
    }

    fn extensions_mut(&mut self) -> &mut Extensions {
        &mut self.extensions
    }
}

impl Window {
    pub fn new(
        width: u16,
        height: u16,
        main_widget: FocusEntry,
        dispatch_sink: Arc<dyn DispatchSink>,
        origin_window_id: Option<WindowId>,
        origin_active_widget: Option<ActiveWidget>,
    ) -> Self {
        let widget_id = rand::random();
        let focus_id = FocusId::new(widget_id);
        let id = rand::random();
        Self {
            id,
            origin: OriginContext::new(origin_window_id.unwrap_or(id), origin_active_widget),
            width,
            height,
            active_buffer_id: None,
            active_buffer_handle: None,
            listeners: AHashMap::default(),
            docked_widgets: IndexMap::default(),
            floating_widgets: IndexMap::default(),
            main_widget: (focus_id, Some(main_widget)),
            detached: None,
            focus_stack: NonEmpty::new(focus_id),
            widget_rects: IndexMap::default(),
            dispatch_sink,
            extensions: Extensions::new(),
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn new_with_active_buffer(
        width: u16,
        height: u16,
        buffer: Arc<RwLock<buffer::core::Buffer>>,
        buffer_handle: BufferHandle,
        dispatch_sink: Arc<dyn DispatchSink>,
        origin_window_id: Option<WindowId>,
        origin_active_widget: Option<ActiveWidget>,
        config: &GlobalConfig,
    ) -> Self {
        let id = rand::random();

        let movement = config.editor_movement.create();
        let editor_mode = config.editor_movement.default_mode();
        let editor = Editor::new(buffer, movement);
        let entry = FocusEntry::new(Box::new(editor), editor_mode);

        let widget_id = rand::random();
        let focus_id = FocusId::new(widget_id);

        Self {
            id,
            origin: OriginContext::new(origin_window_id.unwrap_or(id), origin_active_widget),
            width,
            height,
            active_buffer_id: Some(buffer_handle.id()),
            active_buffer_handle: Some(buffer_handle),
            listeners: AHashMap::default(),
            docked_widgets: IndexMap::default(),
            floating_widgets: IndexMap::default(),
            main_widget: (focus_id, Some(entry)),
            detached: None,
            focus_stack: NonEmpty::new(focus_id),
            widget_rects: IndexMap::default(),
            dispatch_sink,
            extensions: Extensions::new(),
        }
    }

    fn focus_current(&self) -> FocusId {
        self.focus_stack.head
    }

    fn focus_iter_rev(&self) -> impl Iterator<Item = FocusId> + '_ {
        std::iter::once(self.focus_stack.head).chain(self.focus_stack.tail.iter().copied())
    }

    fn focus_promote(&mut self, id: FocusId) {
        if self.focus_stack.head == id {
            return;
        }
        self.focus_stack.tail.retain(|existing| *existing != id);
        self.focus_stack.tail.insert(0, self.focus_stack.head);
        self.focus_stack.head = id;
    }

    fn focus_remove(&mut self, id: FocusId) {
        if self.focus_stack.head == id {
            if self.focus_stack.tail.is_empty() {
                tracing::error!("focus: attempted to remove the last focused widget");
                return;
            }
            self.focus_stack.head = self.focus_stack.tail.remove(0);
        } else {
            self.focus_stack.tail.retain(|existing| *existing != id);
        }
    }

    fn focus_replace(&mut self, old: FocusId, new: FocusId) {
        if self.focus_stack.head == old {
            self.focus_stack.head = new;
        }
        for entry in &mut self.focus_stack.tail {
            if *entry == old {
                *entry = new;
            }
        }
    }

    pub fn register_listener(
        &mut self,
        event_type: TypeId,
        widget_id: WidgetId,
        widget_type: TypeId,
        listener: Arc<dyn RunnableEventListener>,
    ) {
        self.listeners.entry(event_type).or_default().push((widget_id, widget_type, listener));
    }

    pub fn unregister_listener(&mut self, event_type: TypeId, widget_id: WidgetId) {
        if let Some(listeners) = self.listeners.get_mut(&event_type) {
            listeners.retain(|(id, _, _)| *id != widget_id);
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn dispatch_widget_event(
        &mut self,
        event: &Event,
        buffers: &Arc<BufferStore>,
        config: Arc<GlobalConfig>,
        runtime: Arc<GlobalRuntime>,
        dispatch: &DispatchBus,
        actions: &crate::action::ActionRegistry,
        server_snapshot: ServerSnapshot,
        workspace_snapshot: WorkspaceSnapshot<'_>,
        keymaps: Arc<crate::keymap::KeymapRegistry>,
    ) -> Result<(), WindowEventDispatchError> {
        // Every handler reads the window live; each detaches its own widget, and
        // `Window::detached` covers the resulting hole. Raw input dispatch has no
        // pending-key machinery in reach; the runner-built contexts carry the
        // real state.
        //
        // Ops from all phases accumulate and apply once at the end, so a failing
        // listener can't leave the window half-updated.
        let factory = ExecutionContextFactory::new(
            buffers,
            &config,
            &runtime,
            dispatch,
            actions,
            &server_snapshot,
            &keymaps,
            crate::keymap::PendingKeysSnapshot::default(),
        );

        let mut all_ops = self.dispatch_input(event, &factory, workspace_snapshot.clone());
        self.dispatch_listeners(event, &factory, workspace_snapshot, &mut all_ops)?;

        self.apply_window_ops(all_ops, buffers, &config, dispatch).context(ApplyCommandsSnafu)
    }

    /// Input phase: route a terminal event to the widget that should receive it.
    /// Returns the ops that widget's handler queued, or empty if `event` isn't
    /// terminal input, doesn't map to an input, or has no focusable target.
    ///
    /// Note the ordering: [`Self::input_target`] applies the mouse-down focus
    /// change *before* the handler's context is built, so the clicked widget and
    /// every listener below observe the post-click focus.
    fn dispatch_input(
        &mut self,
        event: &Event,
        factory: &ExecutionContextFactory<'_>,
        workspace: WorkspaceSnapshot<'_>,
    ) -> Vec<WindowOp> {
        if event.event_type != TypeId::of::<TerminalEvent>() {
            return Vec::new();
        }
        let Some(term_event) = event.payload.downcast_ref::<crossterm::event::Event>() else {
            return Vec::new();
        };
        let Some(input) = map_terminal_input(term_event) else { return Vec::new() };
        let Some(target) = self.input_target(&input) else { return Vec::new() };

        factory
            .with_focus_widget(self, target.widget_id(), workspace, |widget, ctx| {
                let _ = widget.handle_input(&input, ctx);
            })
            .map(|((), ops)| ops)
            .unwrap_or_default()
    }

    /// Listener phase: run every listener registered for `event`'s type, pushing
    /// the ops each queues onto `all_ops`.
    fn dispatch_listeners(
        &mut self,
        event: &Event,
        factory: &ExecutionContextFactory<'_>,
        workspace: WorkspaceSnapshot<'_>,
        all_ops: &mut Vec<WindowOp>,
    ) -> Result<(), WindowEventDispatchError> {
        // Clone the `Arc` handles out first: the loop needs `&mut self` to detach
        // each target, which rules out holding a borrow into `self.listeners`.
        let targets: Vec<(WidgetId, Arc<dyn RunnableEventListener>)> = self
            .listeners
            .get(&event.event_type)
            .into_iter()
            .flat_map(|listeners| listeners.iter().map(|(id, _, l)| (*id, Arc::clone(l))))
            .collect();

        for (widget_id, listener) in targets {
            let Some((outcome, ops)) =
                factory.with_widget(self, widget_id, workspace.clone(), |taken, ctx| {
                    let widget_type = taken.widget_type();
                    listener.handle_event(
                        taken.as_any_mut(),
                        widget_type,
                        event.event_type,
                        &*event.payload,
                        ctx,
                    )
                })
            else {
                continue;
            };
            all_ops.extend(ops);
            outcome.context(ListenerSnafu)?;
        }
        Ok(())
    }

    pub fn apply_window_ops(
        &mut self,
        ops: Vec<WindowOp>,
        buffers: &Arc<BufferStore>,
        config: &GlobalConfig,
        dispatch: &DispatchBus,
    ) -> Result<(), WindowCommandError> {
        let mut error: Option<WindowCommandError> = None;
        for op in ops {
            match op {
                WindowOp::AddDockedRender { widget_id, widget, position, size, priority } => {
                    self.add_docked_widget_with_id(
                        widget_id,
                        DockedEntry::Render(widget),
                        position,
                        size,
                        priority,
                    );
                }
                WindowOp::AddDockedFocus { focus_id, widget, position, size, priority } => {
                    self.add_docked_widget_with_id(
                        focus_id.widget_id(),
                        DockedEntry::Focus(widget),
                        position,
                        size,
                        priority,
                    );
                }
                WindowOp::AddFloatingRender { widget_id, widget, z_index } => {
                    self.add_floating_widget_with_id(widget_id, widget.into(), z_index);
                }
                WindowOp::AddFloatingFocus { focus_id, widget, z_index } => {
                    self.add_floating_widget_with_id(focus_id.widget_id(), widget.into(), z_index);
                }
                WindowOp::SetMain { focus_id, widget } => {
                    self.set_main_widget(focus_id, widget);
                }
                WindowOp::RemoveWidget { widget_id } => {
                    self.remove_widget(widget_id);
                }
                WindowOp::SetFocus { focus_id } => {
                    let _ = self.set_focus_existing(focus_id);
                }
                WindowOp::PushMode { focus_id, mode, .. } => {
                    if let Err(err) = self.push_mode_for(focus_id, mode) {
                        tracing::error!("Failed to push mode: {err:#}");
                        if error.is_none() {
                            error = Some(WindowCommandError::ModeTransition {
                                location: location!(),
                                source: err,
                            });
                        }
                    }
                }
                WindowOp::SetMode { focus_id, mode, .. } => {
                    if let Err(err) = self.set_mode_for(focus_id, mode) {
                        tracing::error!("Failed to set mode: {err:#}");
                        if error.is_none() {
                            error = Some(WindowCommandError::ModeTransition {
                                location: location!(),
                                source: err,
                            });
                        }
                    }
                }
                WindowOp::PopMode { focus_id, .. } => {
                    if let Err(err) = self.pop_mode_for(focus_id) {
                        tracing::error!("Failed to pop mode: {err:#}");
                        if error.is_none() {
                            error = Some(WindowCommandError::ModeTransition {
                                location: location!(),
                                source: err,
                            });
                        }
                    }
                }
                WindowOp::RegisterListener { event_type, widget_id, widget_type, listener } => {
                    self.register_listener(event_type, widget_id, widget_type, listener);
                }
                WindowOp::UnregisterListener { event_type, widget_id } => {
                    self.unregister_listener(event_type, widget_id);
                }
                WindowOp::WithWidget { widget_id, f } => {
                    if let Some(any) = self.widget_any_mut(widget_id) {
                        f(any);
                    } else {
                        tracing::debug!(widget_id, "reach: target widget not found");
                    }
                }
                WindowOp::SetActiveBuffer { handle } => {
                    let buffer_id = handle.id();
                    let buffer = buffers.get_from_handle(&handle);
                    if let Err(err) = self.set_active_buffer(buffer, handle, dispatch, config) {
                        tracing::error!("Failed to set active buffer: {err:#}");
                        if error.is_none() {
                            error = Some(WindowCommandError::SetActiveBuffer {
                                location: location!(),
                                buffer_id,
                                source: err,
                            });
                        }
                    }
                }
                WindowOp::SetActiveBufferWithSelection { handle, selection } => {
                    let buffer_id = handle.id();
                    let buffer = buffers.get_from_handle(&handle);
                    if let Err(err) = self.set_active_buffer_with_selection(
                        buffer, handle, selection, dispatch, config,
                    ) {
                        tracing::error!("Failed to set active buffer with selection: {err:#}");
                        if error.is_none() {
                            error = Some(WindowCommandError::SetActiveBuffer {
                                location: location!(),
                                buffer_id,
                                source: err,
                            });
                        }
                    }
                }
            }
        }

        if let Some(error) = error { Err(error) } else { Ok(()) }
    }

    pub fn add_docked_widget_with_id(
        &mut self,
        widget_id: WidgetId,
        widget: DockedEntry,
        position: DockPosition,
        size: u16,
        priority: u8,
    ) -> WidgetId {
        self.docked_widgets
            .insert(widget_id, Some(DockedWidget::new(widget, position, size, priority)));
        // Widgets are only added via `apply_window_ops`, which every dispatch path
        // runs after restoring the detached widget — so no slot is empty here.
        // `Option`'s ordering (`None` first) is a harmless total order if that
        // ever stops holding.
        self.docked_widgets.sort_by_key(|_, v| v.as_ref().map(|w| w.priority));
        widget_id
    }

    pub fn add_floating_widget_with_id(
        &mut self,
        widget_id: WidgetId,
        widget: FloatingEntry,
        z_index: u8,
    ) -> WidgetId {
        self.floating_widgets.insert(widget_id, Some(FloatingWidget { widget, z_index }));
        // See `add_docked_widget_with_id`: no slot is empty at insert time.
        self.floating_widgets.sort_by_key(|_, v| v.as_ref().map(|w| w.z_index));
        widget_id
    }

    pub fn remove_widget(&mut self, widget_id: WidgetId) -> bool {
        let focused_id = self.focus_current();
        let was_focused = focused_id.widget_id() == widget_id;
        let focus_id =
            self.focus_entry_ref_by_widget_id(widget_id).map(|_| FocusId::new(widget_id));
        if was_focused {
            tracing::debug!("focus: removing focused widget {widget_id:?}");
            if let Some(mut entry) = self.get_focus_entry_mut(focused_id) {
                tracing::debug!("focus: blurring focused widget {widget_id:?}");
                entry.widget_mut().on_blur();
            }
        }

        // If we remove the main widget we close the window
        if widget_id == self.main_widget_id() {
            self.dispatch_sink.dispatch(
                self.id,
                DispatchMessage::ServerAction(crate::server::ServerAction::CloseWindow {
                    id: self.id,
                }),
            );
            true
        } else {
            let removed = self.docked_widgets.shift_remove(&widget_id).is_some()
                || self.floating_widgets.shift_remove(&widget_id).is_some();

            if removed {
                tracing::debug!("remove_widget: removed widget {widget_id:?}");
                if let Some(focus_id) = focus_id {
                    self.focus_remove(focus_id);
                }
                if was_focused {
                    let new_focus = self.focus_current();
                    if let Some(mut entry) = self.get_focus_entry_mut(new_focus) {
                        tracing::debug!(
                            "focus: restoring to {new_focus:?} after removing {widget_id:?}"
                        );
                        entry.widget_mut().on_focus();
                    } else {
                        tracing::error!(
                            "focus: failed to restore focus after removing {widget_id:?}"
                        );
                    }
                }
            }
            removed
        }
    }

    /// Resolve a widget by id to its inner `&mut dyn Any`, across docked,
    /// floating, and the main widget. A detached (empty) slot resolves to `None`.
    pub(crate) fn widget_any_mut(&mut self, widget_id: WidgetId) -> Option<&mut dyn std::any::Any> {
        if let Some(Some(docked)) = self.docked_widgets.get_mut(&widget_id) {
            return Some(docked.widget.as_any_mut());
        }
        if let Some(Some(floating)) = self.floating_widgets.get_mut(&widget_id) {
            return Some(floating.widget.as_any_mut());
        }
        if self.main_widget.0.widget_id() == widget_id
            && let Some(entry) = self.main_widget.1.as_mut()
        {
            return Some(entry.as_any_mut());
        }
        None
    }

    pub fn get_docket_widget_mut(&mut self, widget_id: WidgetId) -> Option<&mut DockedWidget> {
        self.docked_widgets.get_mut(&widget_id)?.as_mut()
    }

    pub fn get_floating_widget_mut(&mut self, widget_id: WidgetId) -> Option<&mut FloatingWidget> {
        self.floating_widgets.get_mut(&widget_id)?.as_mut()
    }

    fn focus_entry_mut_by_widget_id<'a>(
        &'a mut self,
        widget_id: WidgetId,
    ) -> Option<FocusEntryMut<'a>> {
        if let Some(Some(docked_widget)) = self.docked_widgets.get_mut(&widget_id)
            && let Some(entry) = docked_widget.widget.as_focus_mut()
        {
            return Some(entry);
        }

        if let Some(Some(floating_widget)) = self.floating_widgets.get_mut(&widget_id)
            && let Some(entry) = floating_widget.widget.as_focus_mut()
        {
            return Some(entry);
        }

        if self.main_widget.0.widget_id() == widget_id
            && let Some(entry) = self.main_widget.1.as_mut()
        {
            return Some(FocusEntryMut::Standard(entry));
        }

        None
    }

    fn focus_entry_ref_by_widget_id<'a>(
        &'a self,
        widget_id: WidgetId,
    ) -> Option<FocusEntryRef<'a>> {
        if let Some(Some(docked_widget)) = self.docked_widgets.get(&widget_id)
            && let Some(entry) = docked_widget.widget.as_focus()
        {
            return Some(entry);
        }

        if let Some(Some(floating_widget)) = self.floating_widgets.get(&widget_id)
            && let Some(entry) = floating_widget.widget.as_focus()
        {
            return Some(entry);
        }

        if self.main_widget.0.widget_id() == widget_id
            && let Some(entry) = self.main_widget.1.as_ref()
        {
            return Some(FocusEntryRef::Standard(entry));
        }

        None
    }

    pub fn get_focus_entry_mut<'a>(&'a mut self, focus_id: FocusId) -> Option<FocusEntryMut<'a>> {
        self.focus_entry_mut_by_widget_id(focus_id.widget_id())
    }

    pub fn get_focus_entry<'a>(&'a self, focus_id: FocusId) -> Option<FocusEntryRef<'a>> {
        self.focus_entry_ref_by_widget_id(focus_id.widget_id())
    }

    pub fn main_focus_id(&self) -> FocusId {
        self.main_widget.0
    }

    pub fn main_widget_id(&self) -> WidgetId {
        self.main_widget.0.widget_id()
    }

    /// The main widget's identity. Falls back to the detach record when the main
    /// widget is the one currently in flight, so this stays answerable while its
    /// slot is empty.
    pub fn main_widget_info(&self) -> ActiveWidget {
        let (focus_id, entry) = &self.main_widget;
        if let Some(entry) = entry {
            return ActiveWidget::new(*focus_id, entry.widget_type, entry.modes.current());
        }
        self.detached.unwrap_or_else(|| {
            // Unreachable: `take_widget` is the only thing that empties the slot,
            // and it always records the identity it removed. Report a placeholder
            // rather than panicking — every caller here is already an error path.
            tracing::error!("main widget slot empty with no detach record");
            ActiveWidget::new(*focus_id, TypeId::of::<()>(), DETACHED_MODE)
        })
    }

    /// The focused widget. Resolves against [`Self::detached`] first: while the
    /// focused widget is in flight its slot is empty, so the live lookup would
    /// miss it.
    pub fn focused_widget(&self) -> ActiveWidget {
        let focus_id = self.focus_current();
        match self.detached {
            Some(active) if active.id == focus_id => active,
            _ => self.active_widget(focus_id),
        }
    }

    pub fn focus_stack_most_recent(&self) -> ActiveWidget {
        for id in self.focus_iter_rev() {
            if let Some(info) = self.active_widget_optional(id) {
                return info;
            }
        }
        tracing::error!("Focus stack desynced: no focusable entries; falling back to main widget");
        self.main_widget_info()
    }

    fn active_widget_optional(&self, focus_id: FocusId) -> Option<ActiveWidget> {
        let entry = self.focus_entry_ref_by_widget_id(focus_id.widget_id())?;
        Some(ActiveWidget {
            id: focus_id,
            widget_type: entry.widget_type(),
            mode: entry.modes().current(),
        })
    }

    pub fn active_widget(&self, focus_id: FocusId) -> ActiveWidget {
        if let Some(active) = self.active_widget_optional(focus_id) {
            return active;
        }
        tracing::error!(
            "Active widget lookup failed for {focus_id:?}; falling back to main widget"
        );
        self.main_widget_info()
    }

    pub fn set_active_buffer(
        &mut self,
        buffer: Arc<RwLock<crate::buffer::core::Buffer>>,
        handle: BufferHandle,
        dispatch: &DispatchBus,
        config: &GlobalConfig,
    ) -> Result<(), WindowError> {
        self.set_active_buffer_inner(buffer, handle, None, dispatch, config)
    }

    pub fn set_active_buffer_with_selection(
        &mut self,
        buffer: Arc<RwLock<crate::buffer::core::Buffer>>,
        handle: BufferHandle,
        selection: crate::selection::Selection,
        dispatch: &DispatchBus,
        config: &GlobalConfig,
    ) -> Result<(), WindowError> {
        self.set_active_buffer_inner(buffer, handle, Some(selection), dispatch, config)
    }

    fn set_active_buffer_inner(
        &mut self,
        buffer: Arc<RwLock<crate::buffer::core::Buffer>>,
        handle: BufferHandle,
        selection: Option<crate::selection::Selection>,
        dispatch: &DispatchBus,
        config: &GlobalConfig,
    ) -> Result<(), WindowError> {
        let buffer_id = buffer.read().id;
        let previous = self.active_buffer_id;
        if previous == Some(buffer_id) {
            return Ok(());
        }
        let widget_id = rand::random();
        let movement = config.editor_movement.create();
        let editor_mode = config.editor_movement.default_mode();
        let editor = match selection {
            Some(sel) => Editor::with_selection(buffer, movement, sel),
            None => Editor::new(buffer, movement),
        };
        let entry = FocusEntry::new(Box::new(editor), editor_mode);
        let focus_id = FocusId::new(widget_id);
        self.set_main_widget(focus_id, entry);
        self.set_focus_existing(focus_id)?;
        self.active_buffer_id = Some(buffer_id);
        self.active_buffer_handle = Some(handle);

        if let Some(previous) = previous {
            dispatch.dispatch_event::<UnfocusedBuffer>(previous);
        }
        dispatch.dispatch_event::<FocusedBuffer>(buffer_id);
        Ok(())
    }

    // TODO: This is kind of a footgun -- a user may set an Editor or something to this when they
    // should be going through the set active buffer methods
    pub fn set_main_widget(&mut self, focus_id: FocusId, widget: FocusEntry) {
        let old_main_id = self.main_widget.0;
        self.active_buffer_id = None;
        self.active_buffer_handle = None;
        self.main_widget = (focus_id, Some(widget));
        self.focus_replace(old_main_id, focus_id);
    }

    pub fn set_focus<W: Focusable>(&mut self, handle: FocusHandle<W>) -> Result<(), WindowError> {
        let widget_id = handle.id();
        if self.focus_current() == widget_id {
            return Ok(());
        }

        let expected_type = handle.widget_type_id();
        let Some(entry) = self.get_focus_entry_mut(widget_id) else {
            return MissingFocusWidgetSnafu { widget_id: widget_id.widget_id() }.fail();
        };
        ensure!(
            entry.widget_type() == expected_type,
            WrongWidgetTypeSnafu {
                widget_id: widget_id.widget_id(),
                mode: "focus",
                expected: expected_type,
                actual: entry.widget_type(),
            }
        );

        self.set_focus_existing(widget_id)
    }

    fn set_focus_existing(&mut self, focus_id: FocusId) -> Result<(), WindowError> {
        if self.focus_current() == focus_id {
            return Ok(());
        }

        let prev_id = self.focus_current();
        if let Some(mut prev_entry) = self.get_focus_entry_mut(prev_id) {
            tracing::debug!("focus: blurring {prev_id:?}");
            prev_entry.widget_mut().on_blur();
        }

        let Some(mut entry) = self.get_focus_entry_mut(focus_id) else {
            return MissingFocusWidgetSnafu { widget_id: focus_id.widget_id() }.fail();
        };
        tracing::debug!("focus: focusing {focus_id:?}");
        entry.widget_mut().on_focus();

        self.focus_promote(focus_id);
        Ok(())
    }

    pub fn push_mode<W: Focusable>(
        &mut self,
        handle: FocusHandle<W>,
        mode: ModeId,
    ) -> Result<(), WindowError> {
        self.push_mode_for(handle.id(), mode)
    }

    pub fn set_mode<W: Focusable>(
        &mut self,
        handle: FocusHandle<W>,
        mode: ModeId,
    ) -> Result<(), WindowError> {
        self.set_mode_for(handle.id(), mode)
    }

    pub fn pop_mode<W: Focusable>(
        &mut self,
        handle: FocusHandle<W>,
    ) -> Result<Option<ModeId>, WindowError> {
        self.pop_mode_for(handle.id())
    }

    pub fn push_mode_typed<M: crate::mode::Mode>(
        &mut self,
        handle: FocusHandle<M::Widget>,
    ) -> Result<(), WindowError> {
        self.push_mode(handle, ModeId::new(M::ID))
    }

    fn push_mode_for(&mut self, focus_id: FocusId, mode: ModeId) -> Result<(), WindowError> {
        let Some(widget_type) = self.get_focus_entry(focus_id).map(|e| e.widget_type()) else {
            return MissingFocusWidgetSnafu { widget_id: focus_id.widget_id() }.fail();
        };
        // Validated at enqueue time; we re-check here defensively in case the
        // mode registry changed between push and drain.
        self.validate_mode_for_widget(mode, widget_type)?;
        let Some(mut entry) = self.get_focus_entry_mut(focus_id) else {
            return MissingFocusWidgetSnafu { widget_id: focus_id.widget_id() }.fail();
        };
        entry.modes_mut().push(mode);
        Ok(())
    }

    fn set_mode_for(&mut self, focus_id: FocusId, mode: ModeId) -> Result<(), WindowError> {
        let Some(widget_type) = self.get_focus_entry(focus_id).map(|e| e.widget_type()) else {
            return MissingFocusWidgetSnafu { widget_id: focus_id.widget_id() }.fail();
        };
        self.validate_mode_for_widget(mode, widget_type)?;
        let Some(mut entry) = self.get_focus_entry_mut(focus_id) else {
            return MissingFocusWidgetSnafu { widget_id: focus_id.widget_id() }.fail();
        };
        entry.modes_mut().set(mode);
        Ok(())
    }

    fn pop_mode_for(&mut self, focus_id: FocusId) -> Result<Option<ModeId>, WindowError> {
        let Some(mut entry) = self.get_focus_entry_mut(focus_id) else {
            return MissingFocusWidgetSnafu { widget_id: focus_id.widget_id() }.fail();
        };
        Ok(entry.modes_mut().pop())
    }

    fn validate_mode_for_widget(
        &self,
        mode: ModeId,
        widget_type: TypeId,
    ) -> Result<(), WindowError> {
        let Some(metadata) = mode_registry().get(mode) else {
            return UnknownModeIdSnafu { mode }.fail();
        };
        ensure!(
            metadata.widget_type == widget_type,
            IncompatibleModeWidgetSnafu {
                mode,
                expected_widget: widget_type,
                actual_widget: metadata.widget_type
            }
        );
        Ok(())
    }

    /// Resolve which focus target should receive `input`, applying the
    /// mouse-down focus change as a side effect. This is the `&mut self` prelude
    /// to input dispatch; the caller then detaches the returned target and hands
    /// it its own `&mut` (see [`Window::dispatch_widget_event`]).
    fn input_target(&mut self, input: &TerminalInput) -> Option<FocusId> {
        match input {
            TerminalInput::Key(_) | TerminalInput::Paste(_) => {
                let focused_id = self.focus_current();
                if self.focus_entry_ref_by_widget_id(focused_id.widget_id()).is_none() {
                    tracing::error!("input_target: focused id {focused_id:?} missing focus entry");
                    return None;
                }
                Some(focused_id)
            }
            TerminalInput::Mouse(mouse) => {
                let active = self.widget_at(mouse.column, mouse.row)?;
                if matches!(mouse.kind, crossterm::event::MouseEventKind::Down(_)) {
                    let _ = self.set_focus_existing(active.id);
                }
                Some(active.id)
            }
        }
    }

    fn widget_under_point(&self, x: u16, y: u16) -> Option<WidgetId> {
        for (id, rect) in self.widget_rects.iter().rev() {
            if rect.contains(Position { x, y }) {
                return Some(*id);
            }
        }
        None
    }

    pub fn widget_at(&self, x: u16, y: u16) -> Option<ActiveWidget> {
        let widget_id = self.widget_under_point(x, y)?;
        let focus_id =
            self.focus_entry_ref_by_widget_id(widget_id).map(|_| FocusId::new(widget_id))?;
        self.active_widget_optional(focus_id)
    }

    pub fn render(
        &mut self,
        env: &RenderEnv,
        buffer: &mut ratatui::buffer::Buffer,
        area: Rect,
    ) -> Option<CursorRenderInfo> {
        let mut remaining_area = area;
        self.widget_rects.clear();

        // Layout pass: allocate each docked widget's area (nothing detached yet).
        let mut render_queue: Vec<(WidgetId, Rect)> = vec![];
        for (id, slot) in self.docked_widgets.iter() {
            let Some(item) = slot.as_ref() else { continue };
            let (target_area, new_remaining) = match item.position {
                DockPosition::Top => {
                    let chunks = Layout::default()
                        .direction(Direction::Vertical)
                        .constraints([Constraint::Length(item.size), Constraint::Min(0)])
                        .split(remaining_area);
                    (chunks[0], chunks[1])
                }
                DockPosition::Bottom => {
                    let chunks = Layout::default()
                        .direction(Direction::Vertical)
                        .constraints([Constraint::Min(0), Constraint::Length(item.size)])
                        .split(remaining_area);
                    (chunks[1], chunks[0])
                }
                DockPosition::Left => {
                    let chunks = Layout::default()
                        .direction(Direction::Horizontal)
                        .constraints([Constraint::Length(item.size), Constraint::Min(0)])
                        .split(remaining_area);
                    (chunks[0], chunks[1])
                }
                DockPosition::Right => {
                    let chunks = Layout::default()
                        .direction(Direction::Horizontal)
                        .constraints([Constraint::Min(0), Constraint::Length(item.size)])
                        .split(remaining_area);
                    (chunks[1], chunks[0])
                }
            };

            remaining_area = new_remaining;
            render_queue.push((*id, target_area));
        }

        // Render pass: `render_widget` detaches each widget so a `&Window` (with
        // it absent) can back its `RenderContext` without aliasing its `&mut`.
        for (id, rect) in render_queue {
            self.render_widget(id, rect, env, buffer);
        }

        // Main widget.
        let main_id = self.main_widget_id();
        self.render_widget(main_id, remaining_area, env, buffer);

        // Floating widgets, in z-order.
        let mut floating_ids: Vec<(WidgetId, u8)> = self
            .floating_widgets
            .iter()
            .filter_map(|(id, fw)| fw.as_ref().map(|w| (*id, w.z_index)))
            .collect();
        floating_ids.sort_by_key(|(_, z_index)| *z_index);

        for (id, _) in floating_ids {
            // The floating rect comes from the widget, so read it before detach.
            let Some(Some(fw)) = self.floating_widgets.get(&id) else {
                tracing::error!("Skipping render for floating widget {id:?}: widget not found");
                continue;
            };
            let rect = fw.widget.floating_area(area);
            Clear.render(rect, buffer);
            self.render_widget(id, rect, env, buffer);
        }

        // Nothing is detached here (all restored above), so window reads resolve
        // live.
        let ctx = RenderContext::new(env, &*self);
        self.compute_cursor(&ctx)
    }

    /// Detach `id`, render it into `rect` against a `&Window` with it absent (so
    /// its window reads can't alias its own `&mut`), then
    /// restore it and record its rect.
    fn render_widget(
        &mut self,
        id: WidgetId,
        rect: Rect,
        env: &RenderEnv,
        buffer: &mut ratatui::buffer::Buffer,
    ) {
        let Some(mut taken) = self.take_widget(id) else {
            tracing::error!("Skipping render for widget {id:?}: widget not found");
            return;
        };
        let cwc = taken.render_context(id);
        {
            let ctx = RenderContext::new(env, &*self);
            taken.as_renderable_mut().render(rect, buffer, &ctx, cwc);
        }
        self.restore_widget(taken);
        self.widget_rects.insert(id, rect);
    }

    pub fn compute_cursor(&self, ctx: &RenderContext) -> Option<CursorRenderInfo> {
        let focused_id = self.focus_current();
        let rect = self.widget_rects.get(&focused_id.widget_id())?;

        let cursor =
            self.get_focus_entry(focused_id).and_then(|entry| entry.widget().cursor(*rect, ctx))?;
        Some(CursorRenderInfo {
            primary: PrimaryCursor {
                position: (cursor.primary.x, cursor.primary.y),
                style: cursor.style,
                blink: cursor.blink,
            },
        })
    }

    pub fn get_active_mode(&self) -> ModeId {
        self.focused_widget().mode
    }
}

fn map_terminal_input(event: &crossterm::event::Event) -> Option<TerminalInput> {
    match event {
        crossterm::event::Event::Key(k) => Some(TerminalInput::Key(*k)),
        crossterm::event::Event::Mouse(m) => Some(TerminalInput::Mouse(*m)),
        crossterm::event::Event::Paste(data) => Some(TerminalInput::Paste(data.clone())),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use ratatui::buffer::Buffer;
    use ratatui::layout::Rect;

    use super::*;
    use crate::dispatch::DispatchMessage;
    use crate::dispatch::DispatchSink;
    use crate::mode::register_mode;
    use crate::tui::widget::CurrentWidgetRenderContext;
    use crate::tui::widget::RenderContext;
    use crate::tui::widget::Renderable;

    const OTHER_WIDGET_MODE_ID: &str = "test.window.other.mode";
    const OTHER_WIDGET_ALT_MODE_ID: &str = "test.window.other.mode.alt";

    #[derive(Default)]
    struct OtherWidget;

    impl Renderable for OtherWidget {
        fn render(
            &mut self,
            _area: Rect,
            _buf: &mut Buffer,
            _ctx: &RenderContext,
            _current_widget_context: CurrentWidgetRenderContext,
        ) {
        }

        fn as_any(&self) -> &dyn std::any::Any {
            self
        }

        fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
            self
        }
    }

    impl Focusable for OtherWidget {}

    struct OtherWidgetMode;
    register_mode! {
        OtherWidgetMode {
            const ID: &'static str = OTHER_WIDGET_MODE_ID;
            const TITLE: &'static str = "Other";
            const DESCRIPTION: &'static str = "Mode tied to a different widget type.";
            type Widget = OtherWidget;
        }
    }

    struct OtherWidgetAltMode;
    register_mode! {
        OtherWidgetAltMode {
            const ID: &'static str = OTHER_WIDGET_ALT_MODE_ID;
            const TITLE: &'static str = "Other";
            const DESCRIPTION: &'static str = "Mode tied to a different widget type.";
            type Widget = OtherWidget;
        }
    }

    #[derive(Default)]
    struct Widget2;

    impl Renderable for Widget2 {
        fn render(
            &mut self,
            _area: Rect,
            _buf: &mut Buffer,
            _ctx: &RenderContext,
            _current_widget_context: CurrentWidgetRenderContext,
        ) {
        }

        fn as_any(&self) -> &dyn std::any::Any {
            self
        }

        fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
            self
        }
    }

    impl Focusable for Widget2 {}

    const WIDGET2_MODE: &str = "test.widget2.mode";

    struct Widget2Mode;
    register_mode! {
        Widget2Mode {
            const ID: &'static str = WIDGET2_MODE;
            const TITLE: &'static str = "Other";
            const DESCRIPTION: &'static str = "Filler.";
            type Widget = Widget2;
        }
    }

    struct NoopDispatchSink;

    impl DispatchSink for NoopDispatchSink {
        fn dispatch(&self, _window_id: WindowId, _message: DispatchMessage) {}
    }

    fn make_window() -> Window {
        Window::new(
            100,
            40,
            FocusEntry::new(Box::new(OtherWidget), OTHER_WIDGET_MODE_ID.into()),
            Arc::new(NoopDispatchSink),
            None,
            None,
        )
    }

    #[derive(Default)]
    struct Counter {
        hits: u32,
    }

    impl Renderable for Counter {
        fn render(
            &mut self,
            _area: Rect,
            _buf: &mut Buffer,
            _ctx: &RenderContext,
            _current_widget_context: CurrentWidgetRenderContext,
        ) {
        }
        fn as_any(&self) -> &dyn std::any::Any {
            self
        }
        fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
            self
        }
    }

    #[test]
    fn widget_any_mut_resolves_docked_and_main_and_misses_gone() {
        use crate::tui::widget::DockPosition;
        use crate::tui::widget::DockedEntry;
        use crate::tui::widget::RenderEntry;

        let mut window = make_window();

        // A docked render widget is resolvable and downcasts to its concrete type.
        let docked_id: WidgetId = 4242;
        window.add_docked_widget_with_id(
            docked_id,
            DockedEntry::Render(RenderEntry::new(Box::new(Counter::default()))),
            DockPosition::Bottom,
            1,
            50,
        );
        if let Some(any) = window.widget_any_mut(docked_id) {
            any.downcast_mut::<Counter>().expect("docked widget resolves").hits += 1;
        }
        assert_eq!(
            window.widget_any_mut(docked_id).unwrap().downcast_ref::<Counter>().unwrap().hits,
            1,
            "mutation through widget_any_mut persists"
        );

        // The main widget is resolvable by its id.
        let main_id = window.main_widget_id();
        assert!(window.widget_any_mut(main_id).is_some(), "main widget resolves");

        // A widget that was never added (or was removed) resolves to None.
        assert!(window.widget_any_mut(9999).is_none(), "unknown id is a no-op target");
    }

    /// A second `OtherWidget`, docked and focusable, so scans have more than one
    /// candidate of the same type.
    fn dock_other_widget(window: &mut Window, id: WidgetId) {
        use crate::tui::widget::DockPosition;
        use crate::tui::widget::DockedEntry;

        window.add_docked_widget_with_id(
            id,
            DockedEntry::Focus(FocusEntry::new(Box::new(OtherWidget), OTHER_WIDGET_MODE_ID.into())),
            DockPosition::Bottom,
            1,
            50,
        );
    }

    #[test]
    fn iter_scans_find_widgets_and_exclude_the_detached_one() {
        let mut window = make_window(); // main widget is an `OtherWidget`
        let docked_id: WidgetId = 7777;
        dock_other_widget(&mut window, docked_id);

        // Both focusable `OtherWidget`s are visible; a `Widget2` is not present.
        assert_eq!(window.iter_focus::<OtherWidget>().count(), 2, "sees main + docked");
        assert_eq!(window.iter_render::<OtherWidget>().count(), 2, "iter_render agrees");
        assert_eq!(window.iter_focus::<Widget2>().count(), 0, "absent type yields none");

        // While a widget is detached it must be invisible to the scans — this is
        // the soundness invariant that makes the `&Window` borrow non-aliasing.
        let taken = window.take_widget(docked_id).expect("docked widget detaches");
        assert_eq!(window.iter_focus::<OtherWidget>().count(), 1, "detached one is excluded");

        window.restore_widget(taken);
        assert_eq!(window.iter_focus::<OtherWidget>().count(), 2, "restore re-exposes it");

        // Detaching the main widget excludes it too.
        let main_id = window.main_widget_id();
        let taken_main = window.take_widget(main_id).expect("main widget detaches");
        assert_eq!(window.iter_focus::<OtherWidget>().count(), 1, "main excluded while detached");
        window.restore_widget(taken_main);
        assert_eq!(window.iter_focus::<OtherWidget>().count(), 2, "main restored");
    }

    #[test]
    fn scan_yields_handles_that_address_the_right_widget() {
        let mut window = make_window();
        let docked_id: WidgetId = 7778;
        dock_other_widget(&mut window, docked_id);

        // The handles a scan hands back must be distinct and each must resolve
        // back to the widget it came from — that is what lets a scan feed
        // `with_focus` without a second lookup.
        let handles: Vec<_> = window.iter_focus::<OtherWidget>().map(|(h, _)| h).collect();
        assert_eq!(handles.len(), 2);
        assert_ne!(handles[0], handles[1], "two mounts, two distinct handles");

        let ids: Vec<WidgetId> = handles.iter().map(|h| h.id().widget_id()).collect();
        assert_eq!(ids, vec![window.main_widget_id(), docked_id], "layout order: main, docked");

        for handle in &handles {
            assert!(window.read_focus(*handle).is_some(), "handle resolves back");
        }

        // A handle to the in-flight widget reads as absent: you already hold its
        // `&mut`.
        let docked_handle = handles[1];
        let taken = window.take_widget(docked_id).expect("detaches");
        assert!(window.read_focus(docked_handle).is_none(), "detached reads as absent");
        window.restore_widget(taken);
        assert!(window.read_focus(docked_handle).is_some(), "and comes back");

        // A removed widget's handle stops resolving.
        window.remove_widget(docked_id);
        assert!(window.read_focus(docked_handle).is_none(), "removed handle is dead");
    }

    #[test]
    fn main_ref_answers_only_for_the_main_widget() {
        let mut window = make_window(); // main is an `OtherWidget`
        assert!(window.main_ref::<OtherWidget>().is_some(), "main is an OtherWidget");
        assert!(window.main_ref::<Widget2>().is_none(), "wrong type is an ordinary None");

        // A docked `OtherWidget` must not be mistaken for the main one.
        dock_other_widget(&mut window, 7779);
        assert_eq!(window.iter_focus::<OtherWidget>().count(), 2, "two candidates now");
        assert!(window.main_ref::<OtherWidget>().is_some(), "still resolves to main, not the dock");

        // Main mid-render reads as absent, like any detached widget.
        let taken = window.take_widget(window.main_widget_id()).expect("detaches");
        assert!(window.main_ref::<OtherWidget>().is_none(), "main in flight reads as absent");
        window.restore_widget(taken);
        assert!(window.main_ref::<OtherWidget>().is_some());
    }

    #[test]
    fn scalar_reads_survive_the_detached_widget() {
        // The detach record is what lets the identity reads stay answerable while
        // a slot is empty. Without it these paths hit the `None` and panic.
        let mut window = make_window(); // focus starts on the main widget
        let expected = window.focused_widget();
        let main_id = window.main_widget_id();

        let taken = window.take_widget(main_id).expect("main widget detaches");
        assert_eq!(window.focused_widget(), expected, "focus resolves via the detach record");
        assert_eq!(window.main_widget_info(), expected, "so does main_widget_info");
        assert_eq!(window.get_active_mode(), expected.mode, "and the active mode");

        window.restore_widget(taken);
        assert_eq!(window.focused_widget(), expected, "unchanged once restored");
        assert_eq!(window.main_widget_info(), expected);
    }

    #[test]
    fn detaching_an_unfocused_widget_leaves_focus_alone() {
        let mut window = make_window(); // focus is on main
        let expected = window.focused_widget();

        let docked_id: WidgetId = 4242;
        window.add_docked_widget_with_id(
            docked_id,
            DockedEntry::Focus(FocusEntry::new(Box::new(OtherWidget), OTHER_WIDGET_MODE_ID.into())),
            DockPosition::Bottom,
            1,
            50,
        );

        // The detach record names the docked widget, not the focused one, so the
        // focus read must fall through to the live lookup.
        let taken = window.take_widget(docked_id).expect("docked widget detaches");
        assert_eq!(window.focused_widget(), expected, "still reports the focused main widget");
        window.restore_widget(taken);
        assert_eq!(window.focused_widget(), expected);
    }

    #[test]
    fn push_and_pop_mode_updates_active_mode() {
        let mut window = make_window();
        let handle = FocusHandle::<OtherWidget>::new(window.main_focus_id());

        assert_eq!(window.get_active_mode(), ModeId::new(OTHER_WIDGET_MODE_ID));
        window.push_mode(handle, ModeId::new(OTHER_WIDGET_ALT_MODE_ID)).unwrap();
        assert_eq!(window.get_active_mode(), ModeId::new(OTHER_WIDGET_ALT_MODE_ID));

        let popped = window.pop_mode(handle).unwrap();
        assert_eq!(popped, Some(ModeId::new(OTHER_WIDGET_ALT_MODE_ID)));
        assert_eq!(window.get_active_mode(), ModeId::new(OTHER_WIDGET_MODE_ID));
    }

    #[test]
    fn pop_mode_at_base_returns_none() {
        let mut window = make_window();
        let handle = FocusHandle::<OtherWidget>::new(window.main_focus_id());

        let popped = window.pop_mode(handle).unwrap();
        assert_eq!(popped, None);
        assert_eq!(window.get_active_mode(), ModeId::new(OTHER_WIDGET_MODE_ID));
    }

    #[test]
    fn push_mode_rejects_incompatible_mode() {
        let mut window = make_window();
        let handle = FocusHandle::<OtherWidget>::new(window.main_focus_id());

        let err = window.push_mode(handle, ModeId::new(WIDGET2_MODE)).unwrap_err();
        assert!(matches!(err, WindowError::IncompatibleModeWidget { .. }));
    }
}
