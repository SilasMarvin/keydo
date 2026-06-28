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
use crate::term::InputResult;
use crate::term::TerminalEvent;
use crate::term::TerminalInput;
use crate::tui::widget::CurrentWidget;
use crate::tui::widget::CurrentWidgetRenderContext;
use crate::tui::widget::DockPosition;
use crate::tui::widget::DockedEntry;
use crate::tui::widget::DockedWidget;
use crate::tui::widget::FloatingEntry;
use crate::tui::widget::FloatingWidget;
use crate::tui::widget::FocusEntry;
use crate::tui::widget::FocusEntryMut;
use crate::tui::widget::FocusEntryRef;
use crate::tui::widget::Focusable;
use crate::tui::widget::InputContext;
use crate::tui::widget::RenderContext;
use crate::tui::widget::WidgetId;
use crate::tui::widget::WidgetRenderInfo;
use crate::tui::widget::editor::Editor;
use crate::window::CursorRenderInfo;
use crate::window::PrimaryCursor;
use crate::window::WindowCommand;
use crate::window::WindowSnapshot;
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

#[derive(Debug, PartialEq, Eq, Hash)]
pub struct RenderHandle<T: crate::tui::widget::Renderable> {
    id: WidgetId,
    _marker: PhantomData<T>,
}

// See: https://users.rust-lang.org/t/how-to-copy-phantomdata-of-un-clone-able-types/82229
impl<T: crate::tui::widget::Renderable> Clone for RenderHandle<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T: crate::tui::widget::Renderable> Copy for RenderHandle<T> {}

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

#[derive(Debug, PartialEq, Eq, Hash)]
pub struct FocusHandle<T: Focusable> {
    id: FocusId,
    _marker: PhantomData<T>,
}

impl<T: Focusable> Clone for FocusHandle<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T: Focusable> Copy for FocusHandle<T> {}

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

pub struct Window {
    pub id: WindowId,
    pub origin: OriginContext,
    pub width: u16,
    pub height: u16,
    // TODO: Remove active_buffer_id and only keep active_buffer_handle
    pub active_buffer_id: Option<BufferId>,
    active_buffer_handle: Option<BufferHandle>,
    pub listeners: AHashMap<TypeId, Vec<(WidgetId, TypeId, Box<dyn RunnableEventListener>)>>,
    pub docked_widgets: IndexMap<WidgetId, DockedWidget, RandomState>,
    pub floating_widgets: IndexMap<WidgetId, FloatingWidget, RandomState>,
    pub main_widget: (FocusId, FocusEntry),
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
            main_widget: (focus_id, main_widget),
            focus_stack: NonEmpty::new(focus_id),
            widget_rects: IndexMap::default(),
            dispatch_sink,
            extensions: Extensions::new(),
        }
    }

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
            main_widget: (focus_id, entry),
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
        listener: Box<dyn RunnableEventListener>,
    ) {
        self.listeners.entry(event_type).or_default().push((widget_id, widget_type, listener));
    }

    pub fn unregister_listener(&mut self, event_type: TypeId, widget_id: WidgetId) {
        if let Some(listeners) = self.listeners.get_mut(&event_type) {
            listeners.retain(|(id, _, _)| *id != widget_id);
        }
    }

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
        // Raw input dispatch has no pending-key machinery in reach; the
        // runner-built contexts carry the real state.
        let snapshot = WindowSnapshot::new(self, crate::keymap::PendingKeysSnapshot::default());
        let mut commands = Vec::new();
        let mut ctx = InputContext::new(
            buffers.clone(),
            snapshot,
            &mut commands,
            Arc::clone(&config),
            runtime,
            dispatch.clone(),
            actions,
            server_snapshot,
            workspace_snapshot,
            keymaps,
        );

        if event.event_type == TypeId::of::<TerminalEvent>() {
            if let Some(term_event) = event.payload.downcast_ref::<crossterm::event::Event>() {
                if let Some(input) = map_terminal_input(term_event) {
                    let _ = self.handle_input(&input, &mut ctx);
                }
            }
        }

        if let Some(window_listeners) = self.listeners.get(&event.event_type) {
            for (widget_id, _expected_type, listener) in window_listeners {
                if let Some(docked_widget) = self.docked_widgets.get_mut(widget_id) {
                    let widget = &mut docked_widget.widget;
                    let widget_type = widget.widget_type_id();
                    listener
                        .handle_event(
                            widget.as_any_mut(),
                            widget_type,
                            event.event_type,
                            &*event.payload,
                            &mut ctx,
                        )
                        .context(ListenerSnafu)?;
                } else if let Some(floating_widget) = self.floating_widgets.get_mut(widget_id) {
                    let widget = &mut floating_widget.widget;
                    let widget_type = widget.widget_type_id();
                    listener
                        .handle_event(
                            widget.as_any_mut(),
                            widget_type,
                            event.event_type,
                            &*event.payload,
                            &mut ctx,
                        )
                        .context(ListenerSnafu)?;
                } else if self.main_widget_id() == *widget_id {
                    let widget_type = self.main_widget_info().widget_type;
                    listener
                        .handle_event(
                            self.main_widget.1.as_any_mut(),
                            widget_type,
                            event.event_type,
                            &*event.payload,
                            &mut ctx,
                        )
                        .context(ListenerSnafu)?;
                }
            }
        }

        self.apply_commands(&mut commands, buffers, config.as_ref(), dispatch)
            .context(ApplyCommandsSnafu)
    }

    pub fn apply_commands(
        &mut self,
        commands: &mut Vec<WindowCommand>,
        buffers: &Arc<BufferStore>,
        config: &GlobalConfig,
        dispatch: &DispatchBus,
    ) -> Result<(), WindowCommandError> {
        let mut error: Option<WindowCommandError> = None;
        for command in commands.drain(..) {
            match command {
                WindowCommand::AddDockedRender { widget_id, widget, position, size, priority } => {
                    self.add_docked_widget_with_id(
                        widget_id,
                        DockedEntry::Render(widget),
                        position,
                        size,
                        priority,
                    );
                }
                WindowCommand::AddDockedFocus { focus_id, widget, position, size, priority } => {
                    self.add_docked_widget_with_id(
                        focus_id.widget_id(),
                        DockedEntry::Focus(widget),
                        position,
                        size,
                        priority,
                    );
                }
                WindowCommand::AddFloatingRender { widget_id, widget, z_index } => {
                    self.add_floating_widget_with_id(widget_id, widget.into(), z_index);
                }
                WindowCommand::AddFloatingFocus { focus_id, widget, z_index } => {
                    self.add_floating_widget_with_id(focus_id.widget_id(), widget.into(), z_index);
                }
                WindowCommand::SetMain { focus_id, widget } => {
                    self.set_main_widget(focus_id, widget);
                }
                WindowCommand::RemoveWidget { widget_id } => {
                    self.remove_widget(widget_id);
                }
                WindowCommand::SetFocus { focus_id } => {
                    let _ = self.set_focus_existing(focus_id);
                }
                WindowCommand::PushMode { focus_id, widget_type, mode } => {
                    if let Err(err) = self.push_mode_for(focus_id, widget_type, mode) {
                        tracing::error!("Failed to push mode: {err:#}");
                        if error.is_none() {
                            error = Some(WindowCommandError::ModeTransition {
                                location: location!(),
                                source: err,
                            });
                        }
                    }
                }
                WindowCommand::SetMode { focus_id, widget_type, mode } => {
                    if let Err(err) = self.set_mode_for(focus_id, widget_type, mode) {
                        tracing::error!("Failed to set mode: {err:#}");
                        if error.is_none() {
                            error = Some(WindowCommandError::ModeTransition {
                                location: location!(),
                                source: err,
                            });
                        }
                    }
                }
                WindowCommand::PopMode { focus_id, widget_type } => {
                    if let Err(err) = self.pop_mode_for(focus_id, widget_type) {
                        tracing::error!("Failed to pop mode: {err:#}");
                        if error.is_none() {
                            error = Some(WindowCommandError::ModeTransition {
                                location: location!(),
                                source: err,
                            });
                        }
                    }
                }
                WindowCommand::RegisterListener {
                    event_type,
                    widget_id,
                    widget_type,
                    listener,
                } => {
                    self.register_listener(event_type, widget_id, widget_type, listener);
                }
                WindowCommand::UnregisterListener { event_type, widget_id } => {
                    self.unregister_listener(event_type, widget_id);
                }
                WindowCommand::WithWidget { widget_id, f } => {
                    match self.widget_any_mut(widget_id) {
                        Some(any) => f(any),
                        None => tracing::debug!(widget_id, "reach: target widget not found"),
                    }
                }
                WindowCommand::SetActiveBuffer { handle } => {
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
                WindowCommand::SetActiveBufferWithSelection { handle, selection } => {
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
        self.docked_widgets.insert(widget_id, DockedWidget::new(widget, position, size, priority));
        self.docked_widgets.sort_by_key(|_, v| v.priority);
        widget_id
    }

    pub fn add_floating_widget_with_id(
        &mut self,
        widget_id: WidgetId,
        widget: FloatingEntry,
        z_index: u8,
    ) -> WidgetId {
        self.floating_widgets.insert(widget_id, FloatingWidget { widget, z_index });
        self.floating_widgets.sort_by_key(|_, v| v.z_index);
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
    /// floating, and the main widget. Backs the `WithWidget` reach command.
    pub(crate) fn widget_any_mut(&mut self, widget_id: WidgetId) -> Option<&mut dyn std::any::Any> {
        if let Some(docked) = self.docked_widgets.get_mut(&widget_id) {
            return Some(docked.widget.as_any_mut());
        }
        if let Some(floating) = self.floating_widgets.get_mut(&widget_id) {
            return Some(floating.widget.as_any_mut());
        }
        if self.main_widget.0.widget_id() == widget_id {
            return Some(self.main_widget.1.as_any_mut());
        }
        None
    }

    pub fn get_docket_widget_mut<'a>(
        &'a mut self,
        widget_id: WidgetId,
    ) -> Option<&'a mut DockedWidget> {
        self.docked_widgets.get_mut(&widget_id)
    }

    pub fn get_floating_widget_mut(&mut self, widget_id: WidgetId) -> Option<&mut FloatingWidget> {
        self.floating_widgets.get_mut(&widget_id)
    }

    fn focus_entry_mut_by_widget_id<'a>(
        &'a mut self,
        widget_id: WidgetId,
    ) -> Option<FocusEntryMut<'a>> {
        if let Some(docked_widget) = self.docked_widgets.get_mut(&widget_id) {
            if let Some(entry) = docked_widget.widget.as_focus_mut() {
                return Some(entry);
            }
        }

        if let Some(floating_widget) = self.floating_widgets.get_mut(&widget_id) {
            if let Some(entry) = floating_widget.widget.as_focus_mut() {
                return Some(entry);
            }
        }

        if self.main_widget.0.widget_id() == widget_id {
            return Some(FocusEntryMut::Standard(&mut self.main_widget.1));
        }

        None
    }

    fn focus_entry_ref_by_widget_id<'a>(
        &'a self,
        widget_id: WidgetId,
    ) -> Option<FocusEntryRef<'a>> {
        if let Some(docked_widget) = self.docked_widgets.get(&widget_id) {
            if let Some(entry) = docked_widget.widget.as_focus() {
                return Some(entry);
            }
        }

        if let Some(floating_widget) = self.floating_widgets.get(&widget_id) {
            if let Some(entry) = floating_widget.widget.as_focus() {
                return Some(entry);
            }
        }

        if self.main_widget.0.widget_id() == widget_id {
            return Some(FocusEntryRef::Standard(&self.main_widget.1));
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

    pub fn main_widget_info(&self) -> ActiveWidget {
        let (id, focus_entry) = &self.main_widget;
        ActiveWidget {
            id: *id,
            widget_type: focus_entry.widget_type,
            mode: focus_entry.modes.current(),
        }
    }

    pub fn focused_widget(&self) -> ActiveWidget {
        let focus_id = self.focus_current();
        self.active_widget(focus_id)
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
        self.main_widget = (focus_id, widget);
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
        self.push_mode_for(handle.id(), handle.widget_type_id(), mode)
    }

    pub fn set_mode<W: Focusable>(
        &mut self,
        handle: FocusHandle<W>,
        mode: ModeId,
    ) -> Result<(), WindowError> {
        self.set_mode_for(handle.id(), handle.widget_type_id(), mode)
    }

    pub fn pop_mode<W: Focusable>(
        &mut self,
        handle: FocusHandle<W>,
    ) -> Result<Option<ModeId>, WindowError> {
        self.pop_mode_for(handle.id(), handle.widget_type_id())
    }

    pub fn push_mode_typed<M: crate::mode::Mode>(
        &mut self,
        handle: FocusHandle<M::Widget>,
    ) -> Result<(), WindowError> {
        self.push_mode(handle, ModeId::new(M::ID))
    }

    fn push_mode_for(
        &mut self,
        focus_id: FocusId,
        expected: TypeId,
        mode: ModeId,
    ) -> Result<(), WindowError> {
        self.validate_mode_for_widget(mode, expected)?;
        let Some(mut entry) = self.get_focus_entry_mut(focus_id) else {
            return MissingFocusWidgetSnafu { widget_id: focus_id.widget_id() }.fail();
        };
        ensure!(
            entry.widget_type() == expected,
            WrongWidgetTypeSnafu {
                widget_id: focus_id.widget_id(),
                mode: "push_mode",
                expected,
                actual: entry.widget_type()
            }
        );
        entry.modes_mut().push(mode);
        Ok(())
    }

    fn set_mode_for(
        &mut self,
        focus_id: FocusId,
        expected: TypeId,
        mode: ModeId,
    ) -> Result<(), WindowError> {
        self.validate_mode_for_widget(mode, expected)?;
        let Some(mut entry) = self.get_focus_entry_mut(focus_id) else {
            return MissingFocusWidgetSnafu { widget_id: focus_id.widget_id() }.fail();
        };
        ensure!(
            entry.widget_type() == expected,
            WrongWidgetTypeSnafu {
                widget_id: focus_id.widget_id(),
                mode: "set_mode",
                expected,
                actual: entry.widget_type()
            }
        );
        entry.modes_mut().set(mode);
        Ok(())
    }

    fn pop_mode_for(
        &mut self,
        focus_id: FocusId,
        expected: TypeId,
    ) -> Result<Option<ModeId>, WindowError> {
        let Some(mut entry) = self.get_focus_entry_mut(focus_id) else {
            return MissingFocusWidgetSnafu { widget_id: focus_id.widget_id() }.fail();
        };
        ensure!(
            entry.widget_type() == expected,
            WrongWidgetTypeSnafu {
                widget_id: focus_id.widget_id(),
                mode: "pop_mode",
                expected,
                actual: entry.widget_type()
            }
        );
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

    pub fn handle_input(&mut self, input: &TerminalInput, ctx: &mut InputContext) -> InputResult {
        match input {
            TerminalInput::Key(_) | TerminalInput::Paste(_) => {
                let focused_id = self.focus_current();
                if let Some(mut entry) = self.get_focus_entry_mut(focused_id) {
                    return entry.widget_mut().handle_input(input, ctx);
                }
                tracing::error!("handle_input: focused id {focused_id:?} missing focus entry");
                InputResult::NotHandled
            }
            TerminalInput::Mouse(mouse) => {
                let target = self.widget_at(mouse.column, mouse.row);
                if let Some(active) = target {
                    if matches!(mouse.kind, crossterm::event::MouseEventKind::Down(_)) {
                        let _ = self.set_focus_existing(active.id);
                    }
                    if let Some(mut entry) = self.get_focus_entry_mut(active.id) {
                        return entry.widget_mut().handle_input(input, ctx);
                    }
                }
                InputResult::NotHandled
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
        render_ctx: &RenderContext,
        buffer: &mut ratatui::buffer::Buffer,
        area: Rect,
    ) -> Option<CursorRenderInfo> {
        let mut remaining_area = area;
        self.widget_rects.clear();

        let mut render_queue: Vec<(WidgetId, Rect)> = vec![];

        for (id, item) in self.docked_widgets.iter() {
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

        for (id, rect) in render_queue {
            let Some(widget) = self.docked_widgets.get_mut(&id).map(|entry| &mut entry.widget)
            else {
                tracing::error!("Skipping render for widget {id:?}: widget not found");
                continue;
            };
            match widget {
                DockedEntry::Render(entry) => {
                    let render_context = CurrentWidgetRenderContext::new(CurrentWidget::Render(
                        WidgetRenderInfo::new(id, entry.widget_type),
                    ));
                    entry.widget.render(rect, buffer, render_ctx, render_context);
                }
                DockedEntry::Focus(entry) => {
                    let widget_render_context =
                        CurrentWidgetRenderContext::new(CurrentWidget::Focus(ActiveWidget::new(
                            FocusId(id),
                            entry.widget_type,
                            entry.modes.current(),
                        )));
                    entry.widget.render(rect, buffer, render_ctx, widget_render_context);
                }
            }
            self.widget_rects.insert(id, rect);
        }

        let main_widget_render_context =
            { CurrentWidgetRenderContext::new(CurrentWidget::Focus(self.main_widget_info())) };
        self.main_widget.1.widget.render(
            remaining_area,
            buffer,
            render_ctx,
            main_widget_render_context,
        );
        self.widget_rects.insert(self.main_widget_id(), remaining_area);

        let mut floating_ids: Vec<(WidgetId, u8)> =
            self.floating_widgets.iter().map(|(id, fw)| (*id, fw.z_index)).collect();
        floating_ids.sort_by_key(|(_, z_index)| *z_index);

        for (id, _) in floating_ids {
            let Some(fw) = self.floating_widgets.get_mut(&id) else {
                tracing::error!("Skipping render for floating widget {id:?}: widget not found");
                continue;
            };
            let rect = fw.widget.floating_area(area);
            Clear.render(rect, buffer);
            match &mut fw.widget {
                FloatingEntry::Render(entry) => {
                    let widget_render_context = CurrentWidgetRenderContext::new(
                        CurrentWidget::Render(WidgetRenderInfo::new(id, entry.widget_type)),
                    );
                    entry.widget.render(rect, buffer, render_ctx, widget_render_context);
                }
                FloatingEntry::Focus(entry) => {
                    let widget_render_context =
                        CurrentWidgetRenderContext::new(CurrentWidget::Focus(ActiveWidget::new(
                            FocusId(id),
                            entry.widget_type,
                            entry.modes.current(),
                        )));
                    entry.widget.render(rect, buffer, render_ctx, widget_render_context);
                }
            }
            self.widget_rects.insert(id, rect);
        }
        self.compute_cursor(render_ctx)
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
        let id = self.focus_current();
        self.get_focus_entry(id).map(|entry| entry.modes().current()).unwrap_or_else(|| {
            tracing::error!("Active mode lookup failed for {id:?}; using main widget mode");
            self.main_widget.1.modes.current()
        })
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
        window
            .widget_any_mut(docked_id)
            .and_then(|any| any.downcast_mut::<Counter>())
            .expect("docked widget resolves")
            .hits += 1;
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
