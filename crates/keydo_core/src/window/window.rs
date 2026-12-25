use std::any::TypeId;
use std::cell::LazyCell;
use std::path::PathBuf;
use std::sync::Arc;

use ahash::AHashMap;
use ahash::RandomState;
use indexmap::IndexMap;
use nonempty::NonEmpty;
use parking_lot::RwLock;
use ratatui::buffer::Buffer;
use ratatui::layout::Constraint;
use ratatui::layout::Direction;
use ratatui::layout::Layout;
use ratatui::layout::Position;
use ratatui::layout::Rect;
use ratatui::widgets::Clear;
use ratatui::widgets::Widget;
use smallvec::SmallVec;
use snafu::Location;
use snafu::ResultExt;
use snafu::Snafu;
use snafu::ensure;
use snafu::location;

use super::claim::ActiveClaim;
use super::pending_keys::KeyOutcome;
use super::pending_keys::PendingKeys;
use super::pending_keys::PendingKeysSnapshot;
use crate::action::ActionId;
use crate::action::KeyClaim;
use crate::action::registry::ActionRegistry;
use crate::action::registry::WidgetDispatch;
use crate::attachment::AnyAttachment;
use crate::attachment::Attached;
use crate::attachment::Attachment;
use crate::attachment::AttachmentFlow;
use crate::attachment::AttachmentId;
use crate::attachment::Body;
use crate::attachment::Lifetime;
use crate::buffer::BufferId;
use crate::buffer::events::BufferEdit;
use crate::buffer::events::BufferFocused;
use crate::buffer::events::BufferUnfocused;
use crate::buffer::shared::SharedBuffer;
use crate::buffer::store::BufferHandle;
use crate::context::Global;
use crate::context::InWindow;
use crate::context::Own;
use crate::context::Pass;
use crate::context::Rt;
use crate::context::RuntimeEnv;
use crate::context::WindowAt;
use crate::context::factory::CtxFactory;
use crate::dispatch::DispatchBus;
use crate::dispatch::DispatchSink;
use crate::event::AnyEvent;
use crate::event::Event;
use crate::extensions::Extensions;
use crate::extensions::ExtensionsMut;
use crate::extensions::ExtensionsRef;
use crate::keymap::KeyChord;
use crate::keymap::KeyScope;
use crate::keymap::KeymapRegistry;
use crate::keymap::KeymapTrie;
use crate::keymap::continuation::KeyContinuations;
use crate::mode::ModeId;
use crate::mode::ModeStack;
use crate::multiplexer::ClientEnv;
use crate::selection::Selection;
use crate::server::ServerAction;
use crate::term::MouseEventKind;
use crate::term::TerminalEvent;
use crate::term::TerminalInput;
use crate::term::TerminalInputEvent;
use crate::theme::ui;
use crate::tui::widget::DockPosition;
use crate::tui::widget::DockedEntry;
use crate::tui::widget::DockedWidget;
use crate::tui::widget::FloatingEntry;
use crate::tui::widget::FloatingWidget;
use crate::tui::widget::FocusEntry;
use crate::tui::widget::FocusEntryMut;
use crate::tui::widget::FocusEntryRef;
use crate::tui::widget::Placed;
use crate::tui::widget::WidgetId;
use crate::tui::widget::editor::Editor;
use crate::window::CursorRenderInfo;
use crate::window::PrimaryCursor;
use crate::window::WindowOp;
use crate::window::detach::DetachedWidget;
use crate::window::handle::ActiveWidget;
use crate::window::listener::EventListenerError;
use crate::window::listener::RunnableEventListener;

pub type WindowId = u64;

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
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
#[snafu(visibility(pub(crate)))]
#[non_exhaustive]
pub enum WindowError {
    #[snafu(display("Cannot focus missing widget {widget_id:?}"))]
    #[non_exhaustive]
    MissingFocusWidget {
        #[snafu(implicit)]
        location: Location,
        widget_id: WidgetId,
    },

    #[snafu(display(
        "Widget {widget_id:?} has wrong type for mode {mode}: expected {expected:?}, got {actual:?}"
    ))]
    #[non_exhaustive]
    WrongWidgetType {
        #[snafu(implicit)]
        location: Location,
        widget_id: WidgetId,
        mode: &'static str,
        expected: TypeId,
        actual: TypeId,
    },

    #[snafu(display("Widget {widget_id:?} is attached to another, and never takes focus"))]
    #[non_exhaustive]
    AttachedFocus {
        #[snafu(implicit)]
        location: Location,
        widget_id: WidgetId,
    },

    #[snafu(display("Widget {widget_id:?} not found for pushing mode {mode}"))]
    #[non_exhaustive]
    MissingWidgetForMode {
        #[snafu(implicit)]
        location: Location,
        widget_id: WidgetId,
        mode: &'static str,
    },
}

#[derive(Debug, Snafu)]
#[snafu(visibility(pub(crate)))]
#[non_exhaustive]
pub enum WindowCommandError {
    #[snafu(display("Failed to set active buffer {buffer_id:?}"))]
    #[non_exhaustive]
    SetActiveBuffer {
        #[snafu(implicit)]
        location: Location,
        buffer_id: BufferId,
        source: WindowError,
    },

    #[snafu(display("Failed to apply mode transition"))]
    #[non_exhaustive]
    ModeTransition {
        #[snafu(implicit)]
        location: Location,
        source: WindowError,
    },
}

#[derive(Debug, Snafu)]
#[snafu(visibility(pub(crate)))]
#[non_exhaustive]
pub enum WindowEventDispatchError {
    #[snafu(display("Widget event listener failed"))]
    #[non_exhaustive]
    Listener { source: EventListenerError },

    #[snafu(display("Window command application failed"))]
    #[non_exhaustive]
    ApplyCommands { source: WindowCommandError },
}

/// A window opened; it is the window the event is delivered in.
pub struct WindowOpened;
impl Event for WindowOpened {
    type Payload = ();
    type Scope = InWindow;
}

/// A widget's mode changed, carried by [`ModeChanged`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct ModeChange {
    pub window: WindowId,
    pub widget: WidgetId,
    pub from: ModeId,
    pub to: ModeId,
}

impl ModeChange {
    pub fn new(window: WindowId, widget: WidgetId, from: ModeId, to: ModeId) -> Self {
        Self { window, widget, from, to }
    }
}

/// A widget's current mode changed by a set, push or pop; never fired for one that stays the same.
pub struct ModeChanged;

impl Event for ModeChanged {
    type Payload = ModeChange;
    type Scope = InWindow;
}

pub struct WindowClosed;

impl Event for WindowClosed {
    type Payload = WindowId;
    type Scope = Global;
}

const EMPTY_SLOT_AT_INSERT: &str = "widget slot empty while inserting a widget";

/// Listeners by event type, each with the id of the widget it runs on. Unregistering matches on
/// the id, so it drops every listener a widget registered for the event type.
type EventListeners = AHashMap<TypeId, Vec<(WidgetId, Box<dyn RunnableEventListener>)>>;

pub struct Window {
    pub(crate) id: WindowId,
    pub(crate) origin: OriginContext,
    /// The environment of the client showing this window.
    pub(crate) client_env: ClientEnv,
    pub(crate) width: u16,
    pub(crate) height: u16,
    active: bool,
    active_buffer_handle: Option<BufferHandle>,
    /// The workspace root of the file shown, or `cwd` when none is.
    pub(crate) active_root: PathBuf,
    /// The directory keydo started in.
    cwd: PathBuf,
    listeners: EventListeners,
    // `None` only for the widget out for its own call; see `window/detach.rs`.
    pub(super) docked_widgets: IndexMap<WidgetId, Option<DockedWidget>, RandomState>,
    pub(super) floating_widgets: IndexMap<WidgetId, Option<FloatingWidget>, RandomState>,
    pub(super) main_widget: (FocusId, Option<FocusEntry>),
    /// The currently-detached widget, or `None` when nothing is out.
    pub(super) detached: Option<DetachedWidget>,
    focus_stack: NonEmpty<FocusId>,
    /// What was last drawn, which is what the mouse points at.
    on_screen: WindowLayout,
    dispatch_sink: Arc<dyn DispatchSink>,
    /// Per-window plugin state, keyed by type. Locked so handlers holding `&Window` can write it.
    extensions: RwLock<Extensions>,
    /// The keys typed here that have not resolved into a binding, or that fired the running one.
    pending_keys: PendingKeys,
    /// The claim that the next key goes to, if its widget still takes keys.
    claim: Option<ActiveClaim>,
    /// Attachments on this window's widgets, oldest first.
    attachments: Vec<Attached>,
    /// States taken off their widgets whose `detached` has yet to run.
    detached_states: Vec<Box<dyn AnyAttachment>>,
}

/// Where everything in a window goes: what `Window::layout` works out and `Window::paint`
/// draws.
#[derive(Default, Clone)]
pub struct WindowLayout {
    full: Rect,
    main: Rect,
    /// Every widget that is drawn and where, in the order they are drawn.
    placed: Vec<Placed>,
    cursor: Option<CursorRenderInfo>,
}

impl WindowLayout {
    /// Where the focused widget's cursor is, when it shows one.
    pub fn cursor(&self) -> Option<&CursorRenderInfo> {
        self.cursor.as_ref()
    }

    /// Where `widget` is drawn, if it is.
    pub fn area_of(&self, widget: WidgetId) -> Option<Rect> {
        self.placed.iter().find(|placed| placed.id == widget).map(|placed| placed.area)
    }

    /// Every widget that is drawn and where, in the order they are drawn.
    pub fn placed(&self) -> &[Placed] {
        &self.placed
    }

    /// The topmost widget drawn in the cell at `x`, `y`.
    pub fn widget_at(&self, x: u16, y: u16) -> Option<WidgetId> {
        let at = Position { x, y };
        self.placed.iter().rev().find(|placed| placed.area.contains(at)).map(|placed| placed.id)
    }
}

impl Window {
    pub fn id(&self) -> WindowId {
        self.id
    }

    /// The window, and its focused widget, this window was opened from; itself when none.
    pub fn origin(&self) -> OriginContext {
        self.origin
    }

    pub fn width(&self) -> u16 {
        self.width
    }

    pub fn height(&self) -> u16 {
        self.height
    }

    #[doc(hidden)]
    pub fn set_size(&mut self, width: u16, height: u16) {
        self.width = width;
        self.height = height;
    }

    /// Whether the terminal this window is drawn in has focus, as far as it has said: a terminal
    /// that does not report focus leaves it `true`.
    pub fn is_active(&self) -> bool {
        self.active
    }

    #[doc(hidden)]
    pub fn set_active(&mut self, active: bool) {
        self.active = active;
    }

    /// The buffer the main editor shows, if one does.
    pub fn active_buffer_id(&self) -> Option<BufferId> {
        self.active_buffer_handle.as_ref().map(BufferHandle::id)
    }

    #[cfg(any(feature = "runner", feature = "test-support", test))]
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        width: u16,
        height: u16,
        main_widget: FocusEntry,
        dispatch_sink: Arc<dyn DispatchSink>,
        origin_window_id: Option<WindowId>,
        origin_active_widget: Option<ActiveWidget>,
        client_env: ClientEnv,
        env: &RuntimeEnv,
    ) -> Self {
        let widget_id = WidgetId::fresh();
        let focus_id = FocusId::new(widget_id);
        let id = rand::random();
        Self {
            id,
            origin: OriginContext::new(origin_window_id.unwrap_or(id), origin_active_widget),
            client_env,
            width,
            height,
            active: true,
            active_buffer_handle: None,
            active_root: env.cwd.clone(),
            cwd: env.cwd.clone(),
            listeners: AHashMap::default(),
            docked_widgets: IndexMap::default(),
            floating_widgets: IndexMap::default(),
            main_widget: (focus_id, Some(main_widget)),
            detached: None,
            focus_stack: NonEmpty::new(focus_id),
            on_screen: WindowLayout::default(),
            dispatch_sink,
            extensions: RwLock::new(Extensions::new()),
            pending_keys: PendingKeys::default(),
            claim: None,
            attachments: Vec::new(),
            detached_states: Vec::new(),
        }
    }

    #[cfg(any(feature = "runner", feature = "test-support", test))]
    #[allow(clippy::too_many_arguments)]
    pub fn new_with_active_buffer(
        width: u16,
        height: u16,
        buffer: SharedBuffer,
        buffer_handle: BufferHandle,
        dispatch_sink: Arc<dyn DispatchSink>,
        origin_window_id: Option<WindowId>,
        origin_active_widget: Option<ActiveWidget>,
        client_env: ClientEnv,
        env: &RuntimeEnv,
    ) -> Self {
        let id = rand::random();

        let snapshot = env.live_config.load();
        let movement = snapshot.config.editor_movement.create();
        let editor_mode = snapshot.config.editor_movement.default_mode();
        let active_root = env.roots.root_of(&buffer.read(), &env.cwd);
        let editor = Editor::new(buffer, movement, id);
        let entry = FocusEntry::in_mode(editor, editor_mode);

        let widget_id = WidgetId::fresh();
        let focus_id = FocusId::new(widget_id);

        Self {
            id,
            origin: OriginContext::new(origin_window_id.unwrap_or(id), origin_active_widget),
            client_env,
            width,
            height,
            active: true,
            active_buffer_handle: Some(buffer_handle),
            active_root,
            cwd: env.cwd.clone(),
            listeners: AHashMap::default(),
            docked_widgets: IndexMap::default(),
            floating_widgets: IndexMap::default(),
            main_widget: (focus_id, Some(entry)),
            detached: None,
            focus_stack: NonEmpty::new(focus_id),
            on_screen: WindowLayout::default(),
            dispatch_sink,
            extensions: RwLock::new(Extensions::new()),
            pending_keys: PendingKeys::default(),
            claim: None,
            attachments: Vec::new(),
            detached_states: Vec::new(),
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

    pub(crate) fn register_listener(
        &mut self,
        event_type: TypeId,
        widget_id: WidgetId,
        listener: Box<dyn RunnableEventListener>,
    ) {
        self.listeners.entry(event_type).or_default().push((widget_id, listener));
    }

    pub(crate) fn unregister_listener(&mut self, event_type: TypeId, widget_id: WidgetId) {
        if let Some(listeners) = self.listeners.get_mut(&event_type) {
            listeners.retain(|(id, _)| *id != widget_id);
        }
    }

    /// Hands `event` to this window's widgets; `Ok(true)` when one of them took it.
    #[doc(hidden)]
    pub fn dispatch_widget_event(
        &mut self,
        event: &AnyEvent,
        factory: &CtxFactory<'_>,
    ) -> (Result<bool, WindowEventDispatchError>, Vec<(WindowId, WindowOp)>) {
        let mut all_ops: Vec<(WindowId, WindowOp)> = Vec::new();
        let took_input = self.dispatch_input(event, factory, &mut all_ops);
        let dispatched =
            self.dispatch_listeners(event, factory, &mut all_ops).map(|heard| took_input || heard);

        // Some of these are for other windows, and a failing listener's writes still stand.
        (dispatched, all_ops)
    }

    fn dispatch_input(
        &mut self,
        event: &AnyEvent,
        factory: &CtxFactory<'_>,
        all_ops: &mut Vec<(WindowId, WindowOp)>,
    ) -> bool {
        if event.event_type != TypeId::of::<TerminalEvent>() {
            return false;
        }
        let Some(input_event) = event.payload.downcast_ref::<TerminalInputEvent>() else {
            return false;
        };
        debug_assert_eq!(event.window(), Some(self.id), "input routed to the wrong window");
        let term_event = &input_event.input;
        let Some(input) = TerminalInput::from_crossterm(term_event) else { return false };
        let Some(target) = self.input_target(&input) else { return false };

        let dispatched = factory
            .with_focus_widget(self, target.widget_id(), |widget| widget.handle_input(&input));
        match dispatched {
            Some(((), ops)) => {
                all_ops.extend(ops);
                true
            }
            // `input_target` only ever names a focusable widget, so a miss here
            // means the focus stack or a widget rect is stale.
            None => {
                tracing::error!(
                    widget_id = %target.widget_id(),
                    "input target resolved to no focusable widget"
                );
                false
            }
        }
    }

    /// Listener phase: run every listener registered for `event`'s type, pushing
    /// the ops each queues onto `all_ops`. `Ok(true)` when any listener ran.
    fn dispatch_listeners(
        &mut self,
        event: &AnyEvent,
        factory: &CtxFactory<'_>,
        all_ops: &mut Vec<(WindowId, WindowOp)>,
    ) -> Result<bool, WindowEventDispatchError> {
        let Some(listeners) = self.listeners.remove(&event.event_type) else {
            return Ok(false);
        };
        let result = self.run_listeners(&listeners, event, factory, all_ops);
        self.listeners.insert(event.event_type, listeners);
        result
    }

    fn run_listeners(
        &mut self,
        listeners: &[(WidgetId, Box<dyn RunnableEventListener>)],
        event: &AnyEvent,
        factory: &CtxFactory<'_>,
        all_ops: &mut Vec<(WindowId, WindowOp)>,
    ) -> Result<bool, WindowEventDispatchError> {
        let mut heard = false;
        for (widget_id, listener) in listeners {
            let Some((outcome, ops)) = factory.with_widget(self, *widget_id, |widget| {
                listener.handle_event(widget, event.event_type, &*event.payload)
            }) else {
                continue;
            };
            heard = true;
            all_ops.extend(ops);
            outcome.context(ListenerSnafu)?;
        }
        Ok(heard)
    }

    #[doc(hidden)]
    pub fn apply_window_ops(
        &mut self,
        ops: Vec<WindowOp>,
        env: &RuntimeEnv,
    ) -> Result<(), WindowCommandError> {
        let mut error: Option<WindowCommandError> = None;
        for op in ops {
            match op {
                WindowOp::AddDockedRenderOnly { widget_id, widget, position, size, priority } => {
                    self.add_docked_widget_with_id(
                        widget_id,
                        DockedEntry::RenderOnly(widget),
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
                WindowOp::AddFloatingRenderOnly { widget_id, widget, z_index } => {
                    self.add_floating_widget_with_id(widget_id, widget.into(), z_index);
                }
                WindowOp::AddFloatingFocus { focus_id, widget, z_index } => {
                    self.add_floating_widget_with_id(focus_id.widget_id(), widget.into(), z_index);
                }
                WindowOp::Attach { attached } => {
                    self.attach(attached);
                }
                WindowOp::AttachFloating { attached, widget, z_index } => {
                    self.attach_floating(attached, widget, z_index);
                }
                WindowOp::Detach { id } => {
                    self.detach(id);
                }
                WindowOp::WithAttachment { id, f } => match self.attached_state_mut(id) {
                    Some(state) => f(state.as_any_mut()),
                    None => tracing::debug!(?id, "reach: attachment not found"),
                },
                WindowOp::SetMain { focus_id, widget } => {
                    self.record_leaving(env);
                    self.set_main_widget(focus_id, widget);
                }
                WindowOp::RemoveWidget { widget_id } => {
                    self.remove_widget(widget_id);
                }
                WindowOp::SetFocus { focus_id } => {
                    if let Err(err) = self.set_focus_existing(focus_id) {
                        tracing::error!("Failed to set focus: {err:#}");
                    }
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
                WindowOp::RegisterListener { event_type, widget_id, listener } => {
                    self.register_listener(event_type, widget_id, listener);
                }
                WindowOp::UnregisterListener { event_type, widget_id } => {
                    self.unregister_listener(event_type, widget_id);
                }
                WindowOp::WithWidget { widget_id, f } => {
                    if let Some(any) = self.widget_any_mut(widget_id) {
                        f(any);
                    } else {
                        tracing::debug!(%widget_id, "reach: target widget not found");
                    }
                }
                WindowOp::SetActiveBuffer { handle } => {
                    let buffer_id = handle.id();
                    let buffer = env.buffers.get_from_handle(&handle);
                    if let Err(err) = self.set_active_buffer(buffer, handle, env) {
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
                    let buffer = env.buffers.get_from_handle(&handle);
                    if let Err(err) =
                        self.set_active_buffer_with_selection(buffer, handle, selection, env)
                    {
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

        self.prune_attachments();
        if let Some(error) = error { Err(error) } else { Ok(()) }
    }

    #[doc(hidden)]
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
        // Sorting an empty one would silently reorder the dock, so assert rather
        // than invent a key for it.
        self.docked_widgets.sort_by_key(|_, v| v.as_ref().expect(EMPTY_SLOT_AT_INSERT).priority);
        widget_id
    }

    pub(crate) fn add_floating_widget_with_id(
        &mut self,
        widget_id: WidgetId,
        widget: FloatingEntry,
        z_index: u8,
    ) -> WidgetId {
        self.floating_widgets.insert(widget_id, Some(FloatingWidget { widget, z_index }));
        // See `add_docked_widget_with_id`: no slot is empty at insert time.
        self.floating_widgets.sort_by_key(|_, v| v.as_ref().expect(EMPTY_SLOT_AT_INSERT).z_index);
        widget_id
    }

    /// Puts `attached` on its host, unless the host is gone, never takes focus, or has left the
    /// mode a mode-bound attachment was made in. Returns whether it went on; a state that did not
    /// waits for its `detached` as if it had come off.
    fn attach(&mut self, mut attached: Attached) -> bool {
        let host = attached.host;
        let host_modes = self.host_modes(host).map(|modes| (modes.current(), modes.depth()));
        let nested = self.is_attached_widget(host);
        // A mistake in how the attachment was made, not its host moving on.
        let misuse = match nested {
            true if attached.takes_keys() => Some("it is attached to another widget"),
            true if attached.lifetime != Lifetime::UntilDetached => {
                Some("it is attached to another widget, so lives only as long as that does")
            }
            _ => None,
        };
        if let Some(misuse) = misuse {
            tracing::warn!("attachment to {host:?} in {} refused: {misuse}", attached.mode);
        }
        let refusal = match host_modes {
            _ if misuse.is_some() => misuse,
            None => Some("it is gone"),
            Some((mode, _))
                if mode != attached.mode && attached.lifetime != Lifetime::UntilDetached =>
            {
                Some("it left the mode")
            }
            Some(_)
                if attached.lifetime == Lifetime::WhileFocusedInMode
                    && self.focus_current() != host =>
            {
                Some("it lost focus")
            }
            Some(_) => None,
        };
        if let Some(refusal) = refusal {
            tracing::debug!("attachment to {host:?} in {} dropped: {refusal}", attached.mode);
            if let Body::State { state: Some(state), .. } = attached.body {
                self.detached_states.push(state);
            }
            return false;
        }
        attached.depth = host_modes.map_or(0, |(_, depth)| depth);
        attached.joined = !self.pending_keys.is_mid_sequence();
        self.attachments.push(attached);
        true
    }

    /// Mounts `widget` as a floating attachment, unless its host refuses it. Returns whether it
    /// mounted.
    fn attach_floating(
        &mut self,
        mut attached: Attached,
        widget: FloatingEntry,
        z_index: u8,
    ) -> bool {
        let Some(widget_id) = attached.floating_widget() else { return false };
        if let Body::Floating { keys, .. } = &mut attached.body {
            *keys = matches!(widget, FloatingEntry::Focus(_));
        }
        let mounted = self.attach(attached);
        if mounted {
            self.add_floating_widget_with_id(widget_id, widget, z_index);
        }
        mounted
    }

    /// Takes the attachment `id` names off its widget.
    fn detach(&mut self, id: AttachmentId) {
        if let Some(index) = self.attachments.iter().position(|attached| attached.id == id) {
            self.retire(index);
        }
    }

    /// Takes every attachment off, as the window closes.
    #[doc(hidden)]
    pub fn detach_all(&mut self) {
        while !self.attachments.is_empty() {
            self.retire(self.attachments.len() - 1);
        }
    }

    /// Removes the attachment at `index`, closing its floating widget or setting its state aside
    /// for its `detached`.
    fn retire(&mut self, index: usize) {
        let attached = self.attachments.remove(index);
        match attached.body {
            Body::State { state: Some(state), .. } => self.detached_states.push(state),
            Body::State { state: None, .. } => {
                tracing::error!(id = ?attached.id, "attachment retired while its state was out");
            }
            Body::Floating { widget, .. } => {
                self.remove_widget(widget);
            }
        }
    }

    /// Retires every attachment whose host is gone, has left its mode, or, for one that lives
    /// only while its host is focused, has lost focus.
    fn prune_attachments(&mut self) {
        debug_assert!(self.detached.is_none(), "pruned with a widget in flight");
        let focused = self.focus_current();
        while let Some(index) = self.attachments.iter().position(|attached| {
            attached.outlived_by(self.host_modes(attached.host))
                || (attached.lifetime == Lifetime::WhileFocusedInMode && attached.host != focused)
        }) {
            self.retire(index);
        }
    }

    fn host_modes(&self, host: FocusId) -> Option<&ModeStack> {
        self.get_focus_entry(host).map(|entry| match entry {
            FocusEntryRef::Standard(entry) => &entry.modes,
            FocusEntryRef::Floating(entry) => &entry.modes,
        })
    }

    /// Whether keys reach `widget` now: it is focused, or a live floating attachment.
    fn takes_keys(&self, widget: WidgetId) -> bool {
        let focus_id = FocusId::new(widget);
        self.focus_current() == focus_id
            || self.live_attachments().any(|attached| {
                attached.takes_keys() && attached.floating_widget() == Some(focus_id.widget_id())
            })
    }

    fn is_attached_widget(&self, focus_id: FocusId) -> bool {
        self.attachments
            .iter()
            .any(|attached| attached.floating_widget() == Some(focus_id.widget_id()))
    }

    /// The attachments whose bindings lie over the focused widget's now, oldest first.
    fn live_attachments(&self) -> impl Iterator<Item = &Attached> + '_ {
        self.live_on(self.focus_current())
    }

    /// The attachments whose bindings would lie over `host`'s were it focused, oldest first.
    fn live_on(&self, host: FocusId) -> impl Iterator<Item = &Attached> + '_ {
        let modes = self.host_modes(host);
        self.attachments.iter().filter(move |attached| {
            attached.host == host && modes.is_some_and(|modes| attached.live_in(modes))
        })
    }

    /// The focused widget's keymap with each live attachment's pinned and laid over it, newest
    /// on top.
    #[doc(hidden)]
    pub fn keymap(&self, keymaps: &KeymapRegistry) -> KeymapTrie {
        let focused = self.focused_widget();
        let mut trie = keymaps
            .build_trie(KeyScope::Mode { widget_type: focused.widget_type, mode: focused.mode });
        for attached in self.live_attachments() {
            let top = match &attached.body {
                Body::State { scope, .. } => {
                    let mut top = keymaps.build_trie(*scope);
                    top.pin_to(WidgetDispatch::Attachment(attached.id));
                    top
                }
                Body::Floating { keys: false, .. } => continue,
                Body::Floating { widget, keys: true } => {
                    let Some(widget) = self.active_widget_optional(FocusId::new(*widget)) else {
                        continue;
                    };
                    let mut top = keymaps.build_trie(KeyScope::Mode {
                        widget_type: widget.widget_type,
                        mode: widget.mode,
                    });
                    top.pin_to(WidgetDispatch::Widget(widget.id));
                    top
                }
            };
            trie.merge_over(top);
        }
        trie
    }

    /// Every attachment of type `A` on `host`, oldest first, leaving out one whose own action or
    /// settle is running.
    pub fn attached<A: Attachment>(&self, host: FocusId) -> impl Iterator<Item = &A> + '_ {
        self.attachments
            .iter()
            .filter(move |attached| attached.host == host)
            .filter_map(Attached::downcast_ref::<A>)
    }

    /// The attachment `id` names, unless it is gone or its own action or settle is running.
    pub fn attachment<A: Attachment>(&self, id: AttachmentId) -> Option<&A> {
        self.attachments.iter().find(|attached| attached.id == id)?.downcast_ref::<A>()
    }

    /// The type of each state whose bindings are live over `host` now, oldest first.
    pub fn live_attachment_types(&self, host: FocusId) -> impl Iterator<Item = TypeId> + '_ {
        self.live_on(host).filter_map(Attached::attachment_type)
    }

    fn attached_state_mut(&mut self, id: AttachmentId) -> Option<&mut Box<dyn AnyAttachment>> {
        match &mut self.attachments.iter_mut().find(|attached| attached.id == id)?.body {
            Body::State { state, .. } => state.as_mut(),
            Body::Floating { .. } => None,
        }
    }

    /// `host`'s newest attachment of `attachment_type` whose bindings are live now.
    #[doc(hidden)]
    pub fn newest_live_attachment(
        &self,
        host: WidgetId,
        attachment_type: TypeId,
    ) -> Option<AttachmentId> {
        self.live_on(FocusId::new(host))
            .filter(|attached| attached.attachment_type() == Some(attachment_type))
            .last()
            .map(|attached| attached.id)
    }

    /// The widget the attachment `id` names is on, if it is one of `attachment_type`.
    pub(crate) fn attachment_host(
        &self,
        id: AttachmentId,
        attachment_type: TypeId,
    ) -> Option<FocusId> {
        self.attachments
            .iter()
            .find(|attached| attached.id == id)
            .filter(|attached| attached.attachment_type() == Some(attachment_type))
            .map(|attached| attached.host)
    }

    /// Takes the state of the attachment `id` names out to run it.
    pub(crate) fn take_attached_state(
        &mut self,
        id: AttachmentId,
    ) -> Option<Box<dyn AnyAttachment>> {
        match &mut self.attachments.iter_mut().find(|attached| attached.id == id)?.body {
            Body::State { state, .. } => state.take(),
            Body::Floating { .. } => None,
        }
    }

    /// Puts back a state taken out to run, or retires it if `flow` detaches it.
    pub(crate) fn restore_attached_state(
        &mut self,
        id: AttachmentId,
        restored: Box<dyn AnyAttachment>,
        flow: AttachmentFlow,
    ) {
        let Some(index) = self.attachments.iter().position(|attached| attached.id == id) else {
            self.detached_states.push(restored);
            return;
        };
        if let Body::State { state, .. } = &mut self.attachments[index].body {
            *state = Some(restored);
        }
        if flow == AttachmentFlow::Detach {
            self.retire(index);
        }
    }

    /// Runs `detached` on every state taken off its widget since this last ran, returning what
    /// they queued.
    #[doc(hidden)]
    pub fn run_detached(&mut self, factory: &CtxFactory<'_>) -> Vec<(WindowId, WindowOp)> {
        let mut all_ops = Vec::new();
        while !self.detached_states.is_empty() {
            let states = std::mem::take(&mut self.detached_states);
            let ((), ops) = factory.in_window(self, |ctx| {
                for state in states {
                    state.detached(ctx);
                }
            });
            all_ops.extend(ops);
        }
        all_ops
    }

    pub(crate) fn remove_widget(&mut self, widget_id: WidgetId) -> bool {
        self.attachments
            .retain(|attached| attached.floating_widget().is_none_or(|widget| widget != widget_id));
        let focused_id = self.focus_current();
        let was_focused = focused_id.widget_id() == widget_id;
        let focus_id =
            self.focus_entry_ref_by_widget_id(widget_id).map(|_| FocusId::new(widget_id));
        if was_focused {
            tracing::debug!("focus: removing focused widget {widget_id:?}");
        }

        // If we remove the main widget we close the window
        if widget_id == self.main_widget_id() {
            DispatchBus::new(self.dispatch_sink.clone())
                .dispatch_server_action_in(self.id, ServerAction::CloseWindow { id: self.id });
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
                    if self.get_focus_entry(new_focus).is_some() {
                        tracing::debug!(
                            "focus: restoring to {new_focus:?} after removing {widget_id:?}"
                        );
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

    pub(crate) fn get_focus_entry_mut<'a>(
        &'a mut self,
        focus_id: FocusId,
    ) -> Option<FocusEntryMut<'a>> {
        self.focus_entry_mut_by_widget_id(focus_id.widget_id())
    }

    pub(crate) fn get_focus_entry<'a>(&'a self, focus_id: FocusId) -> Option<FocusEntryRef<'a>> {
        self.focus_entry_ref_by_widget_id(focus_id.widget_id())
    }

    /// Settle every widget, not just the focused one -- work reaches widgets that
    /// aren't. Each is detached for its own call so it can read the rest of the
    /// window without aliasing itself. Returns what the settles queued, for the caller to
    /// apply once they are all done.
    #[doc(hidden)]
    pub fn settle_widgets(&mut self, factory: &CtxFactory<'_>) -> Vec<(WindowId, WindowOp)> {
        // A float settles after the float it is attached to, as it is placed after it.
        let floats: SmallVec<[WidgetId; 4]> = self.floats_in_order().into_iter().collect();
        let widget_ids: SmallVec<[WidgetId; 4]> = std::iter::once(self.main_widget.0.widget_id())
            .chain(self.docked_widgets.keys().copied())
            .chain(floats)
            .collect();

        let mut all_ops = Vec::new();
        for widget_id in widget_ids {
            let settled = factory.with_widget(self, widget_id, |widget| widget.settle());
            if let Some(((), ops)) = settled {
                all_ops.extend(ops);
            }
            let host = FocusId::new(widget_id);
            let states: SmallVec<[AttachmentId; 4]> = self
                .attachments
                .iter()
                .filter(|attached| attached.host == host && attached.attachment_type().is_some())
                .map(|attached| attached.id)
                .collect();
            for id in states {
                let Some(mut state) = self.take_attached_state(id) else { continue };
                let settled =
                    factory.with_focus_widget(self, widget_id, |widget| state.settle(widget));
                let flow = match settled {
                    Some((flow, ops)) => {
                        all_ops.extend(ops);
                        flow
                    }
                    None => AttachmentFlow::Detach,
                };
                self.restore_attached_state(id, state, flow);
            }
        }
        all_ops.extend(self.run_detached(factory));
        all_ops
    }

    /// Moves this window's editor through the edits other windows or no window made, `edits`
    /// being every edit its buffer queued since the last drain. Returns whether it moved.
    #[doc(hidden)]
    pub fn follow_edits(&mut self, edits: &[BufferEdit]) -> bool {
        let buffer = self.active_buffer_id();
        let id = self.id;
        let Some(editor) = self
            .main_widget
            .1
            .as_mut()
            .and_then(|entry| entry.as_any_mut().downcast_mut::<Editor>())
        else {
            return false;
        };
        let mut theirs = edits
            .iter()
            .filter(|edit| buffer == Some(edit.buffer_id) && edit.window != Some(id))
            .map(|edit| &edit.changes)
            .peekable();
        if theirs.peek().is_none() {
            return false;
        }
        editor.follow(theirs);
        true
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
    ///
    /// Panics if neither answers. The main widget is always focusable, so a
    /// detach always records an identity; there is no honest fallback value.
    pub fn main_widget_info(&self) -> ActiveWidget {
        self.active_widget_optional(self.main_widget.0)
            .expect("main widget slot empty and unrecorded: single-detach invariant broken")
    }

    pub fn focused_widget(&self) -> ActiveWidget {
        self.active_widget(self.focus_current())
    }

    /// The keys in effect in this window: what fired the running invocation, else what the claim on
    /// the next key has so far, else what is typed.
    pub fn pending_keys(&self) -> PendingKeysSnapshot {
        if self.pending_keys.fired().is_none()
            && let Some(claim) = self.live_claim()
        {
            return claim.keys.clone();
        }
        self.pending_keys.snapshot()
    }

    /// What can follow the keys typed so far, or `None` while no sequence is unfinished.
    #[doc(hidden)]
    pub fn key_continuations(
        &self,
        keymaps: &KeymapRegistry,
        actions: &ActionRegistry,
    ) -> Option<KeyContinuations> {
        if let Some(claim) = self.live_claim() {
            return claim.continuations(actions);
        }
        let typed = self.pending_keys.unfinished(self.focused_widget().mode());
        if typed.is_empty() {
            return None;
        }
        self.keymap(keymaps).continuations(&typed, actions)
    }

    /// Gives the next key to `claimant`, whose `action` asked for it.
    #[doc(hidden)]
    pub fn claim_key(&mut self, claimant: WidgetId, action: ActionId, claim: KeyClaim) {
        let keys = self.pending_keys.fired().cloned().unwrap_or_default();
        self.claim = Some(ActiveClaim { claimant, action, keys, claim });
    }

    /// The action that the next key goes to, and not to the keymap.
    #[doc(hidden)]
    pub fn claiming_action(&self) -> Option<ActionId> {
        self.live_claim().map(|claim| claim.action)
    }

    /// The claim, while its widget would get the key anyway.
    fn live_claim(&self) -> Option<&ActiveClaim> {
        self.claim.as_ref().filter(|claim| self.takes_keys(claim.claimant))
    }

    pub(crate) fn take_claim(&mut self) -> Option<ActiveClaim> {
        self.claim.take()
    }

    /// The window's plugin state to read, or `None`, logged, while a writer holds it.
    pub fn read_extensions(&self) -> Option<ExtensionsRef<'_>> {
        let guard = self.extensions.try_read().map(ExtensionsRef);
        if guard.is_none() {
            tracing::error!(window = self.id, "window extensions are already locked for writing");
        }
        guard
    }

    /// The window's plugin state to write, or `None`, logged, while anyone else holds it.
    pub fn write_extensions(&self) -> Option<ExtensionsMut<'_>> {
        let guard = self.extensions.try_write().map(ExtensionsMut);
        if guard.is_none() {
            tracing::error!(window = self.id, "window extensions are already locked");
        }
        guard
    }

    /// Feeds one key to this window's keymap, `None` for one keydo has no name for; `counts` is
    /// whether the mode takes count prefixes.
    #[doc(hidden)]
    pub fn on_key(
        &mut self,
        chord: Option<KeyChord>,
        event: crossterm::event::Event,
        trie: &KeymapTrie,
        mode: ModeId,
        counts: bool,
    ) -> Vec<KeyOutcome> {
        // Had its widget still taken keys, this one would have gone to the claim.
        self.claim = None;
        let outcomes = self.pending_keys.on_key(chord, event, trie, mode, counts);
        if !self.pending_keys.is_mid_sequence() {
            for attached in &mut self.attachments {
                attached.joined = true;
            }
        }
        outcomes
    }

    /// What an action that no key fired runs with: the count typed so far, and no keys.
    #[doc(hidden)]
    pub fn typed_count(&self) -> PendingKeysSnapshot {
        self.pending_keys.typed_count()
    }

    /// Returns what was in effect before, for the caller to put back.
    #[doc(hidden)]
    pub fn set_keys_in_flight(
        &mut self,
        keys: Option<PendingKeysSnapshot>,
    ) -> Option<PendingKeysSnapshot> {
        self.pending_keys.set_in_flight(keys)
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

    /// The identity of the focusable widget `focus_id` names, or `None` if there
    /// isn't one.
    pub fn active_widget_optional(&self, focus_id: FocusId) -> Option<ActiveWidget> {
        if let Some(detached) = &self.detached
            && let Some(active) = detached.active
            && active.id == focus_id
        {
            return Some(active);
        }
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

    pub(crate) fn set_active_buffer(
        &mut self,
        buffer: SharedBuffer,
        handle: BufferHandle,
        env: &RuntimeEnv,
    ) -> Result<(), WindowError> {
        self.set_active_buffer_inner(buffer, handle, None, env)
    }

    pub(crate) fn set_active_buffer_with_selection(
        &mut self,
        buffer: SharedBuffer,
        handle: BufferHandle,
        selection: Selection,
        env: &RuntimeEnv,
    ) -> Result<(), WindowError> {
        self.set_active_buffer_inner(buffer, handle, Some(selection), env)
    }

    fn set_active_buffer_inner(
        &mut self,
        buffer: SharedBuffer,
        handle: BufferHandle,
        selection: Option<Selection>,
        env: &RuntimeEnv,
    ) -> Result<(), WindowError> {
        let buffer_id = buffer.read().id;
        let previous = self.active_buffer_id();
        let same_buffer = previous == Some(buffer_id);
        // A place in the buffer already shown is a jump within it, made the same way as a jump
        // to another buffer: a fresh main widget there.
        if same_buffer && selection.is_none() {
            return Ok(());
        }
        if !same_buffer {
            self.record_leaving(env);
        }
        // A buffer left before opens where a window last left it.
        let selection = selection.or_else(|| {
            buffer.read().last_access().map(|access| Selection::point(access.position))
        });
        buffer.write().record_shown();
        let widget_id = WidgetId::fresh();
        let snapshot = env.live_config.load();
        let movement = snapshot.config.editor_movement.create();
        let editor_mode = snapshot.config.editor_movement.default_mode();
        let active_root = env.roots.root_of(&buffer.read(), &env.cwd);
        let mut editor = match selection {
            Some(sel) => Editor::with_selection(buffer, movement, sel, self.id),
            None => Editor::new(buffer, movement, self.id),
        };
        // A jump within the buffer replaces its editor, which hands over what it still owes.
        let replaced = self
            .main_widget
            .1
            .as_mut()
            .and_then(|entry| entry.as_any_mut().downcast_mut::<Editor>());
        match replaced {
            Some(replaced) if same_buffer => editor.take_over(replaced),
            Some(replaced) => editor.keep_recordings(replaced),
            None => {}
        }
        let entry = FocusEntry::in_mode(editor, editor_mode);
        let focus_id = FocusId::new(widget_id);
        self.set_main_widget(focus_id, entry);
        self.set_focus_existing(focus_id)?;
        self.active_buffer_handle = Some(handle);
        self.active_root = active_root;

        if same_buffer {
            return Ok(());
        }
        let dispatch = DispatchBus::new(self.dispatch_sink.clone());
        if let Some(previous) = previous {
            dispatch.dispatch_event_in::<BufferUnfocused>(self.id, previous);
        }
        dispatch.dispatch_event_in::<BufferFocused>(self.id, buffer_id);
        Ok(())
    }

    /// Notes on the buffer shown that it was in use until now, and where.
    #[doc(hidden)]
    pub fn record_leaving(&self, env: &RuntimeEnv) {
        let Some(buffer) = self.active_buffer_id().and_then(|id| env.buffers.get(id)) else {
            return;
        };
        let Some(editor) =
            self.main_widget.1.as_ref().and_then(|entry| entry.as_any().downcast_ref::<Editor>())
        else {
            return;
        };
        let between_chars = editor.movement.cursor_between_chars();
        buffer.write().record_left(editor.document().selection(), self.id, between_chars);
    }

    // Replacing the main widget clears the active buffer. Use set_active_buffer for editors.
    pub(crate) fn set_main_widget(&mut self, focus_id: FocusId, widget: FocusEntry) {
        let old_main_id = self.main_widget.0;
        self.active_buffer_handle = None;
        self.active_root = self.cwd.clone();
        self.main_widget = (focus_id, Some(widget));
        self.focus_replace(old_main_id, focus_id);
    }

    /// Roots the window again from its buffer, after the file it shows moved.
    #[doc(hidden)]
    pub fn follow_retarget(
        &mut self,
        retarget: &crate::buffer::events::Retarget,
        env: &RuntimeEnv,
    ) {
        if self.active_buffer_id() != Some(retarget.buffer_id) {
            return;
        }
        if let Some(buffer) = env.buffers.get(retarget.buffer_id) {
            self.active_root = env.roots.root_of(&buffer.read(), &self.cwd);
        }
    }

    /// Roots the window at `cwd` where it was rooted at `was` for want of a file.
    #[cfg(any(feature = "test-support", test))]
    pub(crate) fn reroot(&mut self, was: &std::path::Path, cwd: &std::path::Path) {
        if self.active_root == was {
            self.active_root = cwd.to_path_buf();
        }
        self.cwd = cwd.to_path_buf();
    }

    fn set_focus_existing(&mut self, focus_id: FocusId) -> Result<(), WindowError> {
        if self.focus_current() == focus_id {
            return Ok(());
        }
        ensure!(
            !self.is_attached_widget(focus_id),
            AttachedFocusSnafu { widget_id: focus_id.widget_id() }
        );

        if self.get_focus_entry(focus_id).is_none() {
            return MissingFocusWidgetSnafu { widget_id: focus_id.widget_id() }.fail();
        }
        tracing::debug!("focus: focusing {focus_id:?}");

        self.focus_promote(focus_id);
        Ok(())
    }

    fn push_mode_for(&mut self, focus_id: FocusId, mode: ModeId) -> Result<(), WindowError> {
        let Some(mut entry) = self.get_focus_entry_mut(focus_id) else {
            return MissingFocusWidgetSnafu { widget_id: focus_id.widget_id() }.fail();
        };
        let from = entry.modes_mut().current();
        entry.modes_mut().push(mode);
        self.prune_attachments();
        self.announce_mode(focus_id, from, mode);
        Ok(())
    }

    fn set_mode_for(&mut self, focus_id: FocusId, mode: ModeId) -> Result<(), WindowError> {
        let Some(mut entry) = self.get_focus_entry_mut(focus_id) else {
            return MissingFocusWidgetSnafu { widget_id: focus_id.widget_id() }.fail();
        };
        let from = entry.modes_mut().current();
        entry.modes_mut().set(mode);
        // A set leaves every mode the host was in, even one it sets again.
        while let Some(index) = self.attachments.iter().position(|attached| {
            attached.host == focus_id && attached.lifetime != Lifetime::UntilDetached
        }) {
            self.retire(index);
        }
        self.prune_attachments();
        self.announce_mode(focus_id, from, mode);
        Ok(())
    }

    fn pop_mode_for(&mut self, focus_id: FocusId) -> Result<Option<ModeId>, WindowError> {
        let Some(mut entry) = self.get_focus_entry_mut(focus_id) else {
            return MissingFocusWidgetSnafu { widget_id: focus_id.widget_id() }.fail();
        };
        let from = entry.modes_mut().current();
        let popped = entry.modes_mut().pop();
        let to = entry.modes_mut().current();
        self.prune_attachments();
        self.announce_mode(focus_id, from, to);
        Ok(popped)
    }

    fn announce_mode(&self, focus_id: FocusId, from: ModeId, to: ModeId) {
        if from == to {
            return;
        }
        let change = ModeChange::new(self.id, focus_id.widget_id(), from, to);
        DispatchBus::new(self.dispatch_sink.clone())
            .dispatch_event_in::<ModeChanged>(self.id, change);
    }

    /// Resolve which focus target should receive `input`. A mouse-down moves
    /// focus to the widget under the cursor before returning it.
    fn input_target(&mut self, input: &TerminalInput) -> Option<FocusId> {
        match input {
            TerminalInput::Key(_) | TerminalInput::Paste(_) => Some(self.focus_current()),
            TerminalInput::Mouse(mouse) => {
                let active = self.widget_at(mouse.column, mouse.row)?;
                if matches!(mouse.kind, MouseEventKind::Down(_))
                    && !self.is_attached_widget(active.id)
                {
                    let _ = self.set_focus_existing(active.id);
                    self.prune_attachments();
                }
                Some(active.id)
            }
        }
    }

    /// The focusable widget last drawn in the cell at `x`, `y`: a click is aimed at what was on
    /// screen, whatever the window has become since.
    pub fn widget_at(&self, x: u16, y: u16) -> Option<ActiveWidget> {
        let widget_id = self.on_screen.widget_at(x, y)?;
        self.active_widget_optional(FocusId::new(widget_id))
    }

    /// The whole window.
    pub fn full(&self) -> Rect {
        Rect::new(0, 0, self.width, self.height)
    }

    /// Where each docked widget goes, in the order they are drawn, and what is left for the main
    /// widget.
    fn docked_areas(&self) -> (SmallVec<[(WidgetId, Rect); 4]>, Rect) {
        let mut remaining = self.full();
        let mut areas = SmallVec::new();
        for (id, slot) in self.docked_widgets.iter() {
            let (position, size) = match slot {
                Some(docked) => (docked.position, docked.size),
                None => match self.detached.as_ref().filter(|out| out.widget_id == *id) {
                    Some(DetachedWidget { docked: Some(docked), .. }) => *docked,
                    _ => continue,
                },
            };
            let (direction, first) = match position {
                DockPosition::Top => (Direction::Vertical, true),
                DockPosition::Bottom => (Direction::Vertical, false),
                DockPosition::Left => (Direction::Horizontal, true),
                DockPosition::Right => (Direction::Horizontal, false),
            };
            let constraints = if first {
                [Constraint::Length(size), Constraint::Min(0)]
            } else {
                [Constraint::Min(0), Constraint::Length(size)]
            };
            let chunks =
                Layout::default().direction(direction).constraints(constraints).split(remaining);
            let (docked, rest) =
                if first { (chunks[0], chunks[1]) } else { (chunks[1], chunks[0]) };
            remaining = rest;
            areas.push((*id, docked));
        }
        (areas, remaining)
    }

    /// Where the main widget goes, clear of the docked widgets, as the window stands.
    pub(crate) fn main_area(&self) -> Rect {
        self.docked_areas().1
    }

    /// Where `id` goes, as the window stands: the area the widget out for its call was placed
    /// in, or the window laid out. `None` when it is hidden or not here.
    pub(crate) fn area_of(&self, rt: Rt<'_>, id: WidgetId) -> Option<Rect> {
        match self.tiled_area_of(id) {
            Some(area) => area,
            None => {
                self.floating_widgets.get(&id)?;
                self.layout_through(rt, Some(id)).area_of(id)
            }
        }
    }

    /// [`Self::area_of`] when it needs no floating widget placed: `id` is out for its call,
    /// docked or main. `None` when it floats or is not here.
    pub(crate) fn tiled_area_of(&self, id: WidgetId) -> Option<Option<Rect>> {
        if let Some(detached) = self.detached.as_ref().filter(|out| out.widget_id == id) {
            return Some(detached.placed);
        }
        let (docked, main) = self.docked_areas();
        if id == self.main_widget_id() {
            return Some(Some(main));
        }
        docked.iter().find(|(docked, _)| *docked == id).map(|(_, area)| Some(*area))
    }

    /// Draws the widget `id` in its slot into `area`.
    fn render_one(
        &self,
        id: WidgetId,
        area: Rect,
        buffer: &mut Buffer,
        rt: Rt<'_>,
        at: WindowAt<'_>,
    ) {
        if let Some(Some(docked)) = self.docked_widgets.get(&id) {
            match &docked.widget {
                DockedEntry::RenderOnly(e) => {
                    e.widget.render(area, buffer, rt, at, Own::render_only(id))
                }
                DockedEntry::Focus(e) => {
                    e.widget.render(area, buffer, rt, at, Own::focus(id, e.modes.current()))
                }
            }
        } else if let Some(Some(floating)) = self.floating_widgets.get(&id) {
            match &floating.widget {
                FloatingEntry::RenderOnly(e) => {
                    e.widget.render(area, buffer, rt, at, Own::render_only(id))
                }
                FloatingEntry::Focus(e) => {
                    e.widget.render(area, buffer, rt, at, Own::focus(id, e.modes.current()))
                }
            }
        } else if let (main, Some(e)) = &self.main_widget
            && main.widget_id() == id
        {
            e.widget.render(area, buffer, rt, at, Own::focus(id, e.modes.current()));
        } else {
            tracing::error!("Skipping render for widget {id:?}: widget not found");
        }
    }

    /// Where the floating widget `id` in its slot goes, asked in `at`'s pass. `None` when it is
    /// out for its call or hidden.
    fn place_one(&self, id: WidgetId, rt: Rt<'_>, at: WindowAt<'_>) -> Option<Rect> {
        match &self.floating_widgets.get(&id)?.as_ref()?.widget {
            FloatingEntry::RenderOnly(e) => e.widget.place(rt, at, Own::render_only(id)),
            FloatingEntry::Focus(e) => e.widget.place(rt, at, Own::focus(id, e.modes.current())),
        }
    }

    /// Where everything in the window goes, as the window stands.
    ///
    /// Reads only, so it answers the same whoever asks: the frame, or a handler between two
    /// frames.
    pub(crate) fn layout(&self, rt: Rt<'_>) -> WindowLayout {
        self.layout_through(rt, None)
    }

    /// [`Self::layout`], with nothing above the floating widget `last` placed.
    fn layout_through(&self, rt: Rt<'_>, last: Option<WidgetId>) -> WindowLayout {
        let full = self.full();
        let (docked, main) = self.docked_areas();
        let tiled = |(id, area): (WidgetId, Rect)| Placed { id, area, floating: false };
        let mut placed: Vec<Placed> = docked.into_iter().map(tiled).collect();
        placed.push(tiled((self.main_widget_id(), main)));
        let tiled_count = placed.len();

        // Found only if a floating widget asks or a frame shows it: finding it lays a document out.
        let focused = self.focus_current().widget_id();
        let focus_floats = self.floating_widgets.contains_key(&focused);
        let beneath_focus = placed
            .iter()
            .find(|placed| placed.id == focused)
            .map(|placed| placed.area)
            .filter(|_| !focus_floats);
        let tiled_only = placed.clone();
        let shown = LazyCell::new(|| {
            let pass = Pass { main, placed: &tiled_only, cursor: &|| None };
            self.cursor_in(beneath_focus?, rt, WindowAt { window: self, pass: Some(pass) })
        });
        let find = || shown.as_ref().map(CursorRenderInfo::position);

        for id in self.floats_in_order() {
            let area = match self.detached.as_ref().filter(|out| out.widget_id == id) {
                Some(out) => out.placed,
                None => {
                    let pass = Pass { main, placed: &placed, cursor: &find };
                    self.place_one(id, rt, WindowAt { window: self, pass: Some(pass) })
                }
            };
            if let Some(area) = area.filter(|area| !area.is_empty()) {
                placed.push(Placed { id, area, floating: true });
            }
            if last == Some(id) {
                break;
            }
        }
        debug_assert!(placed[..tiled_count].iter().all(|placed| !placed.floating));
        let mut layout = WindowLayout { full, main, placed, cursor: None };
        // Only a frame shows the cursor, and a focused floating widget has one once it is placed.
        if last.is_none() {
            layout.cursor = match layout.area_of(focused).filter(|_| focus_floats) {
                Some(area) => {
                    let pass = Pass { main, placed: &layout.placed, cursor: &|| None };
                    self.cursor_in(area, rt, WindowAt { window: self, pass: Some(pass) })
                }
                None => shown.clone(),
            };
        }
        layout
    }

    /// Where the focused widget shows its cursor when drawn in `area`, if it is in its slot and
    /// shows one.
    fn cursor_in(&self, area: Rect, rt: Rt<'_>, at: WindowAt<'_>) -> Option<CursorRenderInfo> {
        let focused = self.focus_current();
        let entry = self.get_focus_entry(focused)?;
        let own = Own::focus(focused.widget_id(), entry.modes().current());
        let cursor = entry.widget().cursor(area, rt, at, own)?;
        Some(CursorRenderInfo {
            primary: PrimaryCursor {
                position: (cursor.primary.x, cursor.primary.y),
                style: cursor.style,
                blink: cursor.blink,
            },
        })
    }

    /// Draws `layout` into `buffer`. Reads only.
    pub(crate) fn paint(&self, rt: Rt<'_>, layout: &WindowLayout, buffer: &mut Buffer) {
        let cursor = || layout.cursor().map(CursorRenderInfo::position);
        let pass = Pass { main: layout.main, placed: &layout.placed, cursor: &cursor };
        let at = WindowAt { window: self, pass: Some(pass) };
        // Widgets draw over the theme's background, so a theme colours the whole window.
        let theme = rt.call.configured.runtime.theme();
        buffer.set_style(layout.full, theme.base());
        let popup = theme.surface(ui::POPUP);
        for placed in &layout.placed {
            // A floating widget draws over what is beneath it, on a blank of its own.
            if placed.floating {
                Clear.render(placed.area, buffer);
                buffer.set_style(placed.area, popup);
            }
            self.render_one(placed.id, placed.area, buffer, rt, at);
        }
    }

    /// Lays the window out as it stands and draws it into `buffer`, returning the layout it drew.
    ///
    /// The layout is kept as what is on screen, for the mouse. Nothing else changes: whatever a
    /// frame shows was settled before it.
    pub(crate) fn draw(&mut self, rt: Rt<'_>, buffer: &mut Buffer) -> &WindowLayout {
        let layout = self.layout(rt);
        self.paint(rt, &layout, buffer);
        self.on_screen = layout;
        &self.on_screen
    }

    /// The floating widgets, in the order they are placed and drawn: by z-index, except that one
    /// attached to another floating widget goes just above it.
    fn floats_in_order(&self) -> Vec<WidgetId> {
        let floating_host = |id: WidgetId| {
            self.host_of(id).filter(|host| self.floating_widgets.contains_key(&host.widget_id()))
        };
        let mut order = Vec::with_capacity(self.floating_widgets.len());
        // Already sorted by z-index, so each level comes out in z order.
        let mut pending: Vec<WidgetId> = self
            .floating_widgets
            .keys()
            .copied()
            .filter(|id| floating_host(*id).is_none())
            .rev()
            .collect();
        while let Some(id) = pending.pop() {
            order.push(id);
            let above = self.floating_widgets.keys().copied();
            let above: SmallVec<[WidgetId; 2]> =
                above.filter(|child| floating_host(*child) == Some(FocusId::new(id))).collect();
            pending.extend(above.into_iter().rev());
        }
        order
    }

    /// The widget the floating widget `id` is attached to, if it is.
    pub(crate) fn host_of(&self, id: WidgetId) -> Option<FocusId> {
        self.attachments
            .iter()
            .find(|attached| attached.floating_widget() == Some(id))
            .map(|attached| attached.host)
    }

    pub fn get_active_mode(&self) -> ModeId {
        self.focused_widget().mode
    }
}

#[cfg(test)]
mod tests {
    use std::any::Any;
    use std::num::NonZeroUsize;
    use std::path::PathBuf;
    use std::process::Command;
    use std::sync::Arc;
    use std::sync::OnceLock;
    use std::sync::atomic::AtomicUsize;
    use std::sync::atomic::Ordering;

    use crossterm::event::Event as CrosstermEvent;
    use crossterm::event::KeyEvent;
    use ratatui::buffer::Buffer;
    use ratatui::layout::Rect;

    use super::*;
    use crate::action::WidgetActionOutcome;
    use crate::command::CommandExt;
    use crate::config::EditorConfig;
    use crate::config::GlobalConfig;
    use crate::config::ThemeConfig;
    use crate::context::Call;
    use crate::context::Ctx;
    use crate::context::CtxMut;
    use crate::context::Of;
    use crate::context::Taken;
    use crate::context::WindowLookup;
    use crate::dispatch::DispatchBus;
    use crate::keymap::LayerId;
    use crate::live_config::LiveConfig;
    use crate::multiplexer::LaunchMode;
    use crate::register_mode;
    use crate::runtime::GlobalRuntime;
    use crate::term::KeyModifiers;
    use crate::term::MouseButton;
    use crate::term::MouseEvent;
    use crate::term::TerminalEvent;
    use crate::test::runtime::NoopDispatchSink;
    use crate::test::runtime::RecordingMultiplexer;
    use crate::test::runtime::env_with_multiplexer;
    use crate::theme::NOCTIS_BORDO;
    use crate::tui::widget::Floatable;
    use crate::tui::widget::FloatingFocusEntry;
    use crate::tui::widget::FloatingRenderOnlyEntry;
    use crate::tui::widget::Focus;
    use crate::tui::widget::Focusable;
    use crate::tui::widget::RenderOnly;
    use crate::tui::widget::RenderOnlyEntry;
    use crate::tui::widget::Renderable;
    use crate::tui::widget::cursor::Cursor;
    use crate::tui::widget::editor::NoopEditorMovementFactory;
    use crate::window::handle::Handle;
    use crate::window::listener::EventListenerError;

    const OTHER_WIDGET_MODE_ID: &str = "test.window.other.mode";
    const OTHER_WIDGET_ALT_MODE_ID: &str = "test.window.other.mode.alt";

    #[derive(Default)]
    struct OtherWidget;

    impl Renderable for OtherWidget {
        type Mount = Focus;

        fn render(&self, _area: Rect, _buf: &mut Buffer, _ctx: Ctx<'_, Of<Self>>) {}
    }

    impl Focusable for OtherWidget {}

    struct OtherWidgetMode;
    impl crate::mode::Mode for OtherWidgetMode {
        const ID: &'static str = OTHER_WIDGET_MODE_ID;
        const TITLE: &'static str = "Other";
        const DESCRIPTION: &'static str = "Mode tied to a different widget type.";
        type Widget = OtherWidget;
    }

    register_mode!(OtherWidgetMode);

    struct OtherWidgetAltMode;
    impl crate::mode::Mode for OtherWidgetAltMode {
        const ID: &'static str = OTHER_WIDGET_ALT_MODE_ID;
        const TITLE: &'static str = "Other";
        const DESCRIPTION: &'static str = "Mode tied to a different widget type.";
        type Widget = OtherWidget;
    }

    register_mode!(OtherWidgetAltMode);

    #[derive(Default)]
    struct Widget2;

    impl Renderable for Widget2 {
        type Mount = Focus;

        fn render(&self, _area: Rect, _buf: &mut Buffer, _ctx: Ctx<'_, Of<Self>>) {}
    }

    impl Focusable for Widget2 {}

    impl Floatable for Widget2 {
        fn place(&self, _ctx: Ctx<'_, Of<Self>>) -> Option<Rect> {
            Some(Rect::new(0, 0, 4, 1))
        }
    }

    const WIDGET2_MODE: &str = "test.widget2.mode";

    struct Widget2Mode;
    impl crate::mode::Mode for Widget2Mode {
        const ID: &'static str = WIDGET2_MODE;
        const TITLE: &'static str = "Other";
        const DESCRIPTION: &'static str = "Filler.";
        type Widget = Widget2;
    }

    register_mode!(Widget2Mode);

    /// Stands in for the runtime, which is what applies a handler's queued writes.
    fn apply_own(window: &mut Window, ops: Vec<(WindowId, WindowOp)>, env: &RuntimeEnv) {
        assert!(ops.iter().all(|(id, _)| *id == window.id), "every op is for this window");
        let own = ops.into_iter().map(|(_, op)| op).collect();
        window.apply_window_ops(own, env).expect("ops applied");
    }

    /// No other windows in a unit test.
    struct NoWindows;

    impl WindowLookup for NoWindows {
        fn window(&self, _window_id: WindowId) -> Option<&Window> {
            None
        }
    }

    /// Runs `run` with the contexts a handler in a lone window is made from.
    fn with_factory<R>(run: impl FnOnce(&CtxFactory<'_>) -> R) -> R {
        let dispatch = DispatchBus::new(Arc::new(NoopDispatchSink));
        run(&CtxFactory::new(test_env(), &dispatch, &NoWindows))
    }

    /// What a part in `window` reads.
    fn read<R>(window: &Window, read: impl FnOnce(Ctx<'_, InWindow>) -> R) -> R {
        with_factory(|factory| factory.read(window, read))
    }

    fn area_of(window: &Window, id: WidgetId) -> Option<Rect> {
        read(window, |ctx| ctx.area_of(id))
    }

    fn make_window() -> Window {
        Window::new(
            100,
            40,
            FocusEntry::new::<OtherWidgetMode>(OtherWidget),
            Arc::new(NoopDispatchSink),
            None,
            None,
            ClientEnv::default(),
            test_env(),
        )
    }

    #[derive(Default)]
    struct Counter {
        hits: u32,
        settles: u32,
    }

    impl Renderable for Counter {
        type Mount = RenderOnly;

        fn render(&self, _area: Rect, _buf: &mut Buffer, _ctx: Ctx<'_, Of<Self>>) {}

        fn settle(&mut self, _ctx: &mut CtxMut<'_, Of<Self>>) {
            self.settles += 1;
        }
    }

    fn settle_once(window: &mut Window) {
        let _ = settle_collecting(window);
    }

    /// Settle every widget and hand back what the settles queued.
    fn settle_collecting(window: &mut Window) -> Vec<(WindowId, WindowOp)> {
        with_factory(|factory| window.settle_widgets(factory))
    }

    /// Queues its own removal the first time it settles, and not again.
    struct SelfCloser {
        asked: bool,
    }

    impl Renderable for SelfCloser {
        type Mount = RenderOnly;

        fn render(&self, _area: Rect, _buf: &mut Buffer, _ctx: Ctx<'_, Of<Self>>) {}

        fn settle(&mut self, ctx: &mut CtxMut<'_, Of<Self>>) {
            if !self.asked {
                ctx.remove();
                self.asked = true;
            }
        }
    }

    fn dock_self_closer(window: &mut Window, id: WidgetId, priority: u8) {
        window.add_docked_widget_with_id(
            id,
            DockedEntry::RenderOnly(RenderOnlyEntry::new(SelfCloser { asked: false })),
            DockPosition::Bottom,
            1,
            priority,
        );
    }

    #[test]
    fn a_settle_can_write_to_its_window() {
        let mut window = make_window();
        let (first, second): (WidgetId, WidgetId) =
            (WidgetId::from_raw(4244), WidgetId::from_raw(4246));
        dock_self_closer(&mut window, first, 50);
        dock_self_closer(&mut window, second, 51);

        let ops = settle_collecting(&mut window);

        // Two of them, so collecting only the last widget's writes would not be enough.
        let removed: Vec<WidgetId> = ops
            .iter()
            .filter_map(|(_, op)| match op {
                WindowOp::RemoveWidget { widget_id } => Some(*widget_id),
                _ => None,
            })
            .collect();
        assert_eq!(removed.len(), 2, "every settle's writes come back, not just the last");
        assert!(removed.contains(&first) && removed.contains(&second));
    }

    #[test]
    fn settle_reaches_render_only_widgets_every_pass() {
        let mut window = make_window();
        let docked_id = WidgetId::from_raw(4243);
        window.add_docked_widget_with_id(
            docked_id,
            DockedEntry::RenderOnly(RenderOnlyEntry::new(Counter::default())),
            DockPosition::Bottom,
            1,
            50,
        );

        settle_once(&mut window);
        settle_once(&mut window);

        assert_eq!(
            window.widget_any_mut(docked_id).unwrap().downcast_ref::<Counter>().unwrap().settles,
            2,
            "render-only widgets settle too, on every pass"
        );
    }

    fn window_with_editor_main(text: &str) -> Window {
        let buffer = crate::buffer::core::Buffer::from_rope_with_source(
            crate::buffer::core::BufferSource::Memory { name: "settle-test".into() },
            ropey::Rope::from_str(text),
            None,
        );
        let editor = Editor::new(
            SharedBuffer::new(buffer),
            crate::tui::widget::editor::movement::EditorMovementFactory::create(
                &NoopEditorMovementFactory,
            ),
            1,
        );
        Window::new(
            100,
            40,
            FocusEntry::in_mode(editor, ModeId::new(OTHER_WIDGET_MODE_ID)),
            Arc::new(NoopDispatchSink),
            None,
            None,
            ClientEnv::default(),
            test_env(),
        )
    }

    #[test]
    fn settling_a_window_reaches_a_document_owned_by_a_widget() {
        // The document is not in the store -- the editor holds it -- so it only
        // settles because the editor forwards.
        let mut window = window_with_editor_main("abc");
        let main_id = window.main_widget_id();

        window
            .widget_any_mut(main_id)
            .unwrap()
            .downcast_mut::<Editor>()
            .unwrap()
            .document
            .set_selection(Selection::single(10, 12));

        settle_once(&mut window);

        let selection = window
            .widget_any_mut(main_id)
            .unwrap()
            .downcast_ref::<Editor>()
            .unwrap()
            .document
            .selection()
            .clone();
        assert_eq!(
            (selection.primary().anchor, selection.primary().head),
            (3, 3),
            "a selection past the end of the rope is clamped by settling"
        );
    }

    #[test]
    fn widget_any_mut_resolves_docked_and_main_and_misses_gone() {
        let mut window = make_window();

        // A docked render widget is resolvable and downcasts to its concrete type.
        let docked_id = WidgetId::from_raw(4242);
        window.add_docked_widget_with_id(
            docked_id,
            DockedEntry::RenderOnly(RenderOnlyEntry::new(Counter::default())),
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
        assert!(
            window.widget_any_mut(WidgetId::from_raw(9999)).is_none(),
            "unknown id is a no-op target"
        );
    }

    /// Runs `f` with the widget `id` out of its slot, reading the window as its own handler does.
    fn lifted<R>(
        window: &mut Window,
        id: WidgetId,
        f: impl FnOnce(Ctx<'_, InWindow>) -> R,
    ) -> Option<R> {
        let env = test_env();
        let dispatch = DispatchBus::new(Arc::new(NoopDispatchSink));
        let call = Call::new(env, &dispatch, &NoWindows);
        let rt = Rt { call: &call };
        window
            .with_detached(rt, id, |_, window| f(Ctx::at(rt, WindowAt::outside_a_pass(window), ())))
    }

    /// A second `OtherWidget`, docked and focusable, so scans have more than one
    /// candidate of the same type.
    fn dock_other_widget(window: &mut Window, id: WidgetId) {
        window.add_docked_widget_with_id(
            id,
            DockedEntry::Focus(FocusEntry::new::<OtherWidgetMode>(OtherWidget)),
            DockPosition::Bottom,
            1,
            50,
        );
    }

    #[test]
    fn a_window_knows_where_its_widgets_go_while_one_of_them_is_out_of_its_slot() {
        let mut window = make_window();
        let (main, docked) = (window.main_widget_id(), WidgetId::from_raw(4242));
        dock_other_widget(&mut window, docked);
        let full = window.full();
        let below = Rect { y: full.height - 1, height: 1, ..full };
        let above = Rect { height: full.height - 1, ..full };
        assert_eq!((area_of(&window, main), area_of(&window, docked)), (Some(above), Some(below)));

        for out in [main, docked] {
            let seen = lifted(&mut window, out, |ctx| {
                (ctx.area_of(out), ctx.area_of(main), ctx.area_of(docked))
            });
            let expected = if out == main { above } else { below };
            assert_eq!(seen, Some((Some(expected), Some(above), Some(below))));
        }
    }

    #[test]
    fn iter_scans_find_widgets_and_exclude_the_detached_one() {
        let mut window = make_window(); // main widget is an `OtherWidget`
        let docked_id = WidgetId::from_raw(7777);
        dock_other_widget(&mut window, docked_id);
        let count = |window: &Window| read(window, |ctx| ctx.read_all::<OtherWidget>().count());

        // Both focusable `OtherWidget`s are visible; a `Widget2` is not present.
        assert_eq!(count(&window), 2, "sees main + docked");
        assert_eq!(read(&window, |ctx| ctx.read_all::<Widget2>().count()), 0, "absent type");

        // While a widget is detached it must be invisible to the scans.
        lifted(&mut window, docked_id, |ctx| {
            assert_eq!(ctx.read_all::<OtherWidget>().count(), 1, "detached one is excluded");
        })
        .expect("docked widget detaches");
        assert_eq!(count(&window), 2, "restore re-exposes it");

        // Detaching the main widget excludes it too.
        let main_id = window.main_widget_id();
        lifted(&mut window, main_id, |ctx| {
            assert_eq!(ctx.read_all::<OtherWidget>().count(), 1, "main excluded");
        })
        .expect("main widget detaches");
        assert_eq!(count(&window), 2, "main restored");
    }

    #[test]
    fn scan_yields_handles_that_address_the_right_widget() {
        let mut window = make_window();
        let docked_id = WidgetId::from_raw(7778);
        dock_other_widget(&mut window, docked_id);

        let handles: Vec<Handle<OtherWidget>> =
            read(&window, |ctx| ctx.read_all::<OtherWidget>().map(|(h, _)| h).collect());
        assert_eq!(handles.len(), 2);
        assert_ne!(handles[0], handles[1], "two mounts, two distinct handles");

        let mut ids: Vec<WidgetId> = handles.iter().map(|h| h.id()).collect();
        ids.sort_unstable();
        let mut expected = vec![window.main_widget_id(), docked_id];
        expected.sort_unstable();
        assert_eq!(ids, expected, "one handle for each widget");

        for handle in &handles {
            assert!(read(&window, |ctx| ctx.read(*handle).is_some()), "handle resolves back");
        }

        // A removed widget's handle stops resolving.
        let docked_handle = Handle::<OtherWidget>::new(docked_id);
        window.remove_widget(docked_id);
        assert!(read(&window, |ctx| ctx.read(docked_handle).is_none()), "removed handle is dead");
    }

    #[test]
    fn read_main_answers_only_for_the_main_widget() {
        let mut window = make_window(); // main is an `OtherWidget`
        let main_is =
            |window: &Window| read(window, |ctx| ctx.read_main::<OtherWidget>().is_some());
        assert!(main_is(&window), "main is an OtherWidget");
        assert!(
            read(&window, |ctx| ctx.read_main::<Widget2>().is_none()),
            "wrong type is an ordinary None"
        );

        // A docked `OtherWidget` must not be mistaken for the main one.
        dock_other_widget(&mut window, WidgetId::from_raw(7779));
        assert_eq!(read(&window, |ctx| ctx.read_all::<OtherWidget>().count()), 2);
        assert!(main_is(&window), "still resolves to main, not the dock");
    }

    #[test]
    #[cfg(debug_assertions)]
    #[should_panic(expected = "read itself")]
    fn a_widget_reading_itself_while_out_of_its_slot_is_caught() {
        let mut window = make_window();
        let docked_id = WidgetId::from_raw(7780);
        dock_other_widget(&mut window, docked_id);
        let docked = Handle::<OtherWidget>::new(docked_id);
        lifted(&mut window, docked_id, |ctx| ctx.read(docked).is_some());
    }

    /// A floating widget placed against the main widget, wherever that is.
    struct BesideMain;

    impl Renderable for BesideMain {
        type Mount = RenderOnly;

        fn render(&self, _: Rect, _: &mut Buffer, _: Ctx<'_, Of<Self>>) {}
    }

    impl Floatable for BesideMain {
        fn place(&self, ctx: Ctx<'_, Of<Self>>) -> Option<Rect> {
            ctx.read_main::<OtherWidget>().map(|_| Rect::new(0, 0, 4, 1))
        }
    }

    #[test]
    fn a_float_placed_while_the_main_widget_is_out_reads_it_as_absent() {
        let mut window = make_window();
        let float = WidgetId::from_raw(7781);
        let entry = FloatingEntry::RenderOnly(FloatingRenderOnlyEntry::new(BesideMain));
        window.add_floating_widget_with_id(float, entry, 1);
        let main = window.main_widget_id();

        let placed = lifted(&mut window, main, |ctx| ctx.area_of(float));

        assert_eq!(placed, Some(None), "it hides rather than tripping the self-read check");
    }

    #[test]
    #[cfg(debug_assertions)]
    #[should_panic(expected = "read itself")]
    fn the_main_widget_reading_itself_while_out_of_its_slot_is_caught() {
        let mut window = make_window();
        let main = window.main_widget_id();
        lifted(&mut window, main, |ctx| ctx.read_main::<OtherWidget>().is_some());
    }

    #[test]
    fn scalar_reads_survive_the_detached_widget() {
        // The detach record is what lets the identity reads stay answerable while
        // a slot is empty. Without it these paths hit the `None` and panic.
        let mut window = make_window(); // focus starts on the main widget
        let expected = window.focused_widget();
        let main_id = window.main_widget_id();

        lifted(&mut window, main_id, |ctx| {
            assert_eq!(ctx.focused_widget(), expected, "focus resolves via the detach record");
            assert_eq!(ctx.main_widget(), expected, "so does the main widget");
            assert_eq!(ctx.window().get_active_mode(), expected.mode(), "and the active mode");
        })
        .expect("main widget detaches");

        assert_eq!(window.focused_widget(), expected, "unchanged once restored");
        assert_eq!(window.main_widget_info(), expected);
    }

    #[test]
    fn focus_stack_most_recent_does_not_skip_the_detached_widget() {
        // A focus stack with more than one entry: if the detached widget were
        // invisible to the scan, this would silently return the *other* entry
        // instead of erroring — the failure this guards is a wrong answer, not a
        // missing one.
        let mut window = make_window();
        let docked_id = WidgetId::from_raw(4343);
        dock_other_widget(&mut window, docked_id);
        let docked_focus = FocusId::new(docked_id);
        window.set_focus_existing(docked_focus).expect("docked widget is focusable");

        let expected = window.focus_stack_most_recent();
        assert_eq!(expected.id, docked_focus, "the docked widget is most recent");

        lifted(&mut window, docked_id, |ctx| {
            let most_recent = ctx.window().focus_stack_most_recent();
            assert_eq!(most_recent, expected, "detached entry still answers");
        })
        .expect("docked widget detaches");
        assert_eq!(window.focus_stack_most_recent(), expected, "unchanged once restored");
    }

    #[test]
    fn detaching_a_render_only_widget_still_records_the_detach() {
        // A render-only widget has no focus identity, so the record carries only
        // its id — which is what keeps `detached` populated for the decorator
        // widgets (status line, gutters) this mechanism exists to serve.
        let mut window = make_window();
        let render_id = WidgetId::from_raw(4444);
        window.add_docked_widget_with_id(
            render_id,
            DockedEntry::RenderOnly(RenderOnlyEntry::new(Counter::default())),
            DockPosition::Bottom,
            1,
            50,
        );

        let expected_focus = window.focused_widget();
        lifted(&mut window, render_id, |ctx| {
            let w = ctx.window();
            let detached = w.detached.as_ref().expect("a render-only detach is recorded");
            assert_eq!(detached.widget_id, render_id);
            assert!(detached.active.is_none(), "render-only widgets have no focus identity");
            assert_eq!(w.focused_widget(), expected_focus, "focus is unaffected");
        })
        .expect("render-only widget detaches");
        assert!(window.detached.is_none(), "record cleared on restore");
    }

    #[test]
    fn detaching_an_unfocused_widget_leaves_focus_alone() {
        let mut window = make_window(); // focus is on main
        let expected = window.focused_widget();

        let docked_id = WidgetId::from_raw(4242);
        dock_other_widget(&mut window, docked_id);

        // The detach record names the docked widget, not the focused one, so the
        // focus read must fall through to the live lookup.
        lifted(&mut window, docked_id, |ctx| {
            assert_eq!(ctx.focused_widget(), expected, "still reports the focused main widget");
        })
        .expect("docked widget detaches");
        assert_eq!(window.focused_widget(), expected);
    }

    /// Mounts a `Widget2` attached to whatever `window` has focused, while it stays focused.
    fn mount_floating(window: &mut Window) -> FocusId {
        let floating = FocusId::new(WidgetId::fresh());
        let host = window.focused_widget();
        let attached = Attached::floating(
            host.id,
            host.mode,
            Lifetime::WhileFocusedInMode,
            floating.widget_id(),
        );
        let entry = FloatingFocusEntry::new::<Widget2Mode>(Widget2);
        assert!(
            window.attach_floating(attached, entry.into(), 10),
            "the host is focused in its mode"
        );
        floating
    }

    type Told = Arc<parking_lot::Mutex<Option<TypeId>>>;

    /// Keeps the type of `host` as `ctx` reads it while the float is placed.
    fn probe(host: Option<WidgetId>, told: &Told, ctx: Ctx<'_, InWindow>) {
        let host = host.and_then(|id| ctx.window().widget_any(id));
        *told.lock() = host.map(|widget| widget.type_id());
    }

    /// A floating widget that keeps the type of the widget it floats over, read as it is placed.
    struct HostProbe {
        host: Option<WidgetId>,
        told: Told,
    }

    impl Renderable for HostProbe {
        type Mount = RenderOnly;

        fn render(&self, _: Rect, _: &mut Buffer, _: Ctx<'_, Of<Self>>) {}
    }

    impl Floatable for HostProbe {
        fn place(&self, ctx: Ctx<'_, Of<Self>>) -> Option<Rect> {
            probe(self.host, &self.told, ctx.in_window());
            Some(Rect::new(0, 0, 4, 1))
        }
    }

    /// [`HostProbe`], taking keys.
    struct FocusProbe {
        host: Option<WidgetId>,
        told: Told,
    }

    impl Renderable for FocusProbe {
        type Mount = Focus;

        fn render(&self, _: Rect, _: &mut Buffer, _: Ctx<'_, Of<Self>>) {}
    }

    impl Focusable for FocusProbe {}

    impl Floatable for FocusProbe {
        fn place(&self, ctx: Ctx<'_, Of<Self>>) -> Option<Rect> {
            probe(self.host, &self.told, ctx.in_window());
            Some(Rect::new(0, 0, 4, 1))
        }
    }

    struct FocusProbeMode;
    impl crate::mode::Mode for FocusProbeMode {
        const ID: &'static str = "test.window.focus_probe.mode";
        const TITLE: &'static str = "Probe";
        const DESCRIPTION: &'static str = "Filler.";
        type Widget = FocusProbe;
    }

    register_mode!(FocusProbeMode);

    /// A main widget that counts how often it is asked where its cursor is.
    struct CursorAsked(Arc<AtomicUsize>);

    impl Renderable for CursorAsked {
        type Mount = Focus;

        fn render(&self, _: Rect, _: &mut Buffer, _: Ctx<'_, Of<Self>>) {}
    }

    impl Focusable for CursorAsked {
        fn cursor(&self, _: Rect, _: Ctx<'_, Of<Self>>) -> Option<Cursor> {
            self.0.fetch_add(1, Ordering::SeqCst);
            None
        }
    }

    /// A floating widget that goes where the cursor beneath it is.
    struct AtTheCursor;

    impl Renderable for AtTheCursor {
        type Mount = RenderOnly;

        fn render(&self, _: Rect, _: &mut Buffer, _: Ctx<'_, Of<Self>>) {}
    }

    impl Floatable for AtTheCursor {
        fn place(&self, ctx: Ctx<'_, Of<Self>>) -> Option<Rect> {
            let at = ctx.cursor().unwrap_or_default();
            Some(Rect::new(at.x, at.y, 4, 1))
        }
    }

    #[test]
    fn placing_a_floating_widget_finds_the_cursor_only_if_one_beneath_it_asks() {
        let asked = Arc::new(AtomicUsize::new(0));
        let main = FocusEntry::in_mode(CursorAsked(Arc::clone(&asked)), ModeId::new("test.cursor"));
        let mut window = Window::new(
            100,
            40,
            main,
            Arc::new(NoopDispatchSink),
            None,
            None,
            ClientEnv::default(),
            test_env(),
        );
        let probe = || {
            let probe = HostProbe { host: None, told: Arc::default() };
            FloatingEntry::RenderOnly(FloatingRenderOnlyEntry::new(probe))
        };
        let at_the_cursor = FloatingEntry::RenderOnly(FloatingRenderOnlyEntry::new(AtTheCursor));
        let [below, asks, above] = [5001, 5002, 5003].map(WidgetId::from_raw);
        window.add_floating_widget_with_id(below, probe(), 1);
        window.add_floating_widget_with_id(asks, at_the_cursor, 2);
        window.add_floating_widget_with_id(above, probe(), 3);

        let has_area = lifted(&mut window, below, |ctx| ctx.area_of(below).is_some());
        assert_eq!(has_area, Some(true));
        assert_eq!(asked.load(Ordering::SeqCst), 0, "nothing placed asked for the cursor");

        lifted(&mut window, above, |_| ()).expect("it is in the window");
        assert_eq!(asked.load(Ordering::SeqCst), 1, "the widget beneath asked, once");
    }

    #[test]
    fn a_call_lays_its_window_out_once_however_often_it_asks() {
        let asked = Arc::new(AtomicUsize::new(0));
        let main = FocusEntry::in_mode(CursorAsked(Arc::clone(&asked)), ModeId::new("test.cursor"));
        let mut window = Window::new(
            100,
            40,
            main,
            Arc::new(NoopDispatchSink),
            None,
            None,
            ClientEnv::default(),
            test_env(),
        );
        let at_the_cursor = FloatingEntry::RenderOnly(FloatingRenderOnlyEntry::new(AtTheCursor));
        let float = WidgetId::from_raw(5101);
        window.add_floating_widget_with_id(float, at_the_cursor, 1);

        let answers = with_factory(|factory| {
            factory.read(&window, |ctx| {
                let first: Vec<Placed> = ctx.placed().collect();
                (first, ctx.placed().collect::<Vec<_>>(), ctx.area_of(float), ctx.cursor())
            })
        });

        let (first, second, area, _) = answers;
        assert_eq!(first, second);
        assert!(area.is_some());
        assert_eq!(asked.load(Ordering::SeqCst), 1, "one layout found the cursor once");
    }

    fn draw(window: &mut Window) {
        let mut buffer = Buffer::empty(window.full());
        with_factory(|factory| {
            factory.draw(window, &mut buffer);
        });
    }

    #[test]
    fn the_window_is_drawn_on_the_theme_background_and_its_floats_on_the_popup_one() {
        let mut window = window_with_editor_main("text\n");
        mount_floating(&mut window);
        let env = crate::test::runtime::env(EditorConfig::default());
        let before = GlobalConfig::clone(&env.live_config().load().config);
        let after = GlobalConfig { theme: ThemeConfig::new(NOCTIS_BORDO), ..before };
        let runtime = GlobalRuntime::built_in().expect("runtime");
        let runtime = runtime.with_theme(&after.theme).expect("loads");
        let background = runtime.theme().get(ui::BACKGROUND).bg.expect("noctis_bordo sets one");
        let popup = runtime.theme().get(ui::POPUP).bg.expect("and one for popups");
        let (live_config, _writer) = LiveConfig::new(Arc::new(after), Arc::new(runtime));
        let env = env.with_live_config(live_config);
        let dispatch = DispatchBus::new(Arc::new(NoopDispatchSink));
        let area = window.full();
        let mut buffer = Buffer::empty(area);

        CtxFactory::new(&env, &dispatch, &NoWindows).draw(&mut window, &mut buffer);

        assert_eq!(buffer[(area.width - 1, area.height - 1)].bg, background, "past the text");
        assert_eq!(buffer[(3, 0)].bg, popup, "inside the float");
    }

    #[test]
    fn a_floating_attachment_reads_the_widget_it_is_attached_to_as_it_is_placed() {
        let mut window = window_with_editor_main("text\n");
        let told = Told::default();
        let host = window.focused_widget();
        let floating = FocusId::new(WidgetId::fresh());
        let attached = Attached::floating(
            host.id,
            host.mode,
            Lifetime::WhileFocusedInMode,
            floating.widget_id(),
        );
        let probe = FocusProbe { host: Some(host.id()), told: Arc::clone(&told) };
        let entry = FloatingFocusEntry::new::<FocusProbeMode>(probe);
        assert!(window.attach_floating(attached, entry.into(), 10));

        draw(&mut window);

        assert_eq!(*told.lock(), Some(TypeId::of::<Editor>()));
    }

    /// Attaches a render-only [`HostProbe`] to the focused widget, returning its id.
    fn attach_render_only(window: &mut Window, told: &Told) -> WidgetId {
        let host = window.focused_widget();
        let widget_id = WidgetId::fresh();
        let attached = Attached::floating(host.id, host.mode, Lifetime::WhileInMode, widget_id);
        let probe = HostProbe { host: Some(host.id()), told: Arc::clone(told) };
        let entry = FloatingRenderOnlyEntry::new(probe);
        assert!(window.attach_floating(attached, FloatingEntry::RenderOnly(entry), 10));
        widget_id
    }

    #[test]
    fn a_render_only_attachment_reads_its_host_as_it_is_placed() {
        let mut window = window_with_editor_main("text\n");
        let told = Told::default();
        attach_render_only(&mut window, &told);

        draw(&mut window);

        assert_eq!(*told.lock(), Some(TypeId::of::<Editor>()));
    }

    #[test]
    fn a_render_only_attachment_comes_down_when_its_host_leaves_its_mode() {
        let mut window = make_window();
        let widget_id = attach_render_only(&mut window, &Told::default());

        let focus_id = window.main_focus_id();
        apply(
            &mut window,
            WindowOp::SetMode { focus_id, mode: ModeId::new(OTHER_WIDGET_ALT_MODE_ID) },
        );

        assert!(!window.floating_widgets.contains_key(&widget_id));
        assert!(window.attachments.is_empty());
    }

    type ToldArea = Arc<parking_lot::Mutex<Option<Option<Rect>>>>;

    /// A render-only widget that keeps where its host is drawn, as it is placed.
    struct HostArea {
        host: WidgetId,
        told: ToldArea,
    }

    impl Renderable for HostArea {
        type Mount = RenderOnly;

        fn render(&self, _: Rect, _: &mut Buffer, _: Ctx<'_, Of<Self>>) {}
    }

    impl Floatable for HostArea {
        fn place(&self, ctx: Ctx<'_, Of<Self>>) -> Option<Rect> {
            *self.told.lock() = Some(ctx.area_of(self.host));
            Some(Rect::new(0, 0, 1, 1))
        }
    }

    /// Attaches a render-only [`HostArea`] at `z_index` to the floating widget `host`.
    fn attach_to_float(
        window: &mut Window,
        host: FocusId,
        z_index: u8,
        lifetime: Lifetime,
    ) -> (WidgetId, ToldArea, bool) {
        let told = ToldArea::default();
        let widget_id = WidgetId::fresh();
        let attached = Attached::floating(host, ModeId::new(WIDGET2_MODE), lifetime, widget_id);
        let probe = HostArea { host: host.widget_id(), told: Arc::clone(&told) };
        let entry = FloatingRenderOnlyEntry::new(probe);
        let mounted = window.attach_floating(attached, FloatingEntry::RenderOnly(entry), z_index);
        (widget_id, told, mounted)
    }

    #[test]
    fn a_render_only_attachment_on_a_floating_one_is_placed_above_it_whatever_its_z() {
        let mut window = window_with_editor_main("text\n");
        let floating = mount_floating(&mut window);
        let (_, told, mounted) = attach_to_float(&mut window, floating, 1, Lifetime::UntilDetached);
        assert!(mounted);

        draw(&mut window);

        assert_eq!(*told.lock(), Some(Some(Rect::new(0, 0, 4, 1))), "its host was placed first");
    }

    #[test]
    fn a_render_only_attachment_comes_down_with_the_floating_one_it_is_on() {
        let mut window = window_with_editor_main("text\n");
        let floating = mount_floating(&mut window);
        let (widget_id, _, _) = attach_to_float(&mut window, floating, 11, Lifetime::UntilDetached);

        apply(&mut window, WindowOp::RemoveWidget { widget_id: floating.widget_id() });

        assert!(!window.floating_widgets.contains_key(&widget_id));
        assert!(window.attachments.is_empty());
    }

    #[test]
    fn a_float_attached_to_a_float_goes_just_above_it_past_one_in_between() {
        let mut window = window_with_editor_main("text\n");
        let host = mount_floating(&mut window);
        let between = WidgetId::fresh();
        let entry = FloatingFocusEntry::new::<Widget2Mode>(Widget2);
        window.add_floating_widget_with_id(between, entry.into(), 11);
        let (child, _, _) = attach_to_float(&mut window, host, 12, Lifetime::UntilDetached);

        let order = window.floats_in_order();

        assert_eq!(order, [host.widget_id(), child, between]);
    }

    #[test]
    fn a_float_that_takes_keys_cannot_attach_to_an_attached_float() {
        let mut window = window_with_editor_main("text\n");
        let host = mount_floating(&mut window);
        let widget_id = WidgetId::fresh();
        let attached =
            Attached::floating(host, ModeId::new(WIDGET2_MODE), Lifetime::UntilDetached, widget_id);
        let entry = FloatingFocusEntry::new::<Widget2Mode>(Widget2);

        assert!(!window.attach_floating(attached, entry.into(), 11));
        assert!(!window.floating_widgets.contains_key(&widget_id));
    }

    #[test]
    fn a_host_leaving_its_mode_takes_down_its_float_and_what_is_attached_to_that() {
        let mut window = make_window();
        let host = mount_floating(&mut window);
        let (child, _, _) = attach_to_float(&mut window, host, 11, Lifetime::UntilDetached);

        let focus_id = window.main_focus_id();
        apply(
            &mut window,
            WindowOp::SetMode { focus_id, mode: ModeId::new(OTHER_WIDGET_ALT_MODE_ID) },
        );

        assert!(!is_mounted(&window, host));
        assert!(!window.floating_widgets.contains_key(&child));
        assert!(window.attachments.is_empty());
    }

    #[test]
    fn an_attachment_on_a_floating_one_bound_to_its_mode_is_refused() {
        let mut window = window_with_editor_main("text\n");
        let floating = mount_floating(&mut window);

        let (_, _, mounted) = attach_to_float(&mut window, floating, 11, Lifetime::WhileInMode);

        assert!(!mounted, "an attachment on a floating one lives only as long as its host");
    }

    #[test]
    fn an_attachment_on_a_floating_one_that_needs_it_focused_is_refused() {
        let mut window = window_with_editor_main("text\n");
        let floating = mount_floating(&mut window);

        let (widget_id, _, mounted) =
            attach_to_float(&mut window, floating, 11, Lifetime::WhileFocusedInMode);

        assert!(!mounted, "a floating attachment is never focused");
        assert!(!window.floating_widgets.contains_key(&widget_id));
    }

    /// A count attached to `window`'s main widget for `lifetime`.
    struct Tally(u32);

    impl Attachment for Tally {
        const TITLE: &'static str = "Tally";
        type Widget = OtherWidget;
    }

    fn attach_tally(window: &mut Window, lifetime: Lifetime) -> AttachmentId {
        let host = window.main_widget_info();
        let id = AttachmentId::next();
        assert!(window.attach(Attached::state(id, host.id, host.mode, lifetime, Tally(0))));
        id
    }

    fn live_floating_ids(window: &Window) -> Vec<WidgetId> {
        window.live_attachments().filter_map(Attached::floating_widget).collect()
    }

    fn live_ids(window: &Window) -> Vec<AttachmentId> {
        window.live_attachments().map(|attached| attached.id).collect()
    }

    fn is_attached(window: &Window, id: AttachmentId) -> bool {
        window.attachments.iter().any(|attached| attached.id == id)
    }

    fn apply(window: &mut Window, op: WindowOp) {
        window.apply_window_ops(vec![op], test_env()).expect("op applies");
    }

    fn click_at(column: u16, row: u16) -> TerminalInput {
        TerminalInput::Mouse(MouseEvent::new(
            MouseEventKind::Down(MouseButton::Left),
            column,
            row,
            KeyModifiers::empty(),
        ))
    }

    fn is_mounted(window: &Window, floating: FocusId) -> bool {
        window.floating_widgets.contains_key(&floating.widget_id())
    }

    #[test]
    fn a_floating_attachment_leaves_focus_where_it_was_and_its_keys_are_live_over_it() {
        let mut window = make_window();
        let main = window.focused_widget();

        let floating = mount_floating(&mut window);

        assert_eq!(window.focused_widget(), main, "focus stays on the widget underneath");
        assert_eq!(live_floating_ids(&window), vec![floating.widget_id()]);
        let mode = window.active_widget(floating).mode;
        assert_eq!(mode, ModeId::new(WIDGET2_MODE), "in the floating widget's own mode");
    }

    #[test]
    fn a_mode_pushed_over_its_host_quiets_a_floating_attachment_until_popped() {
        let mut window = make_window();
        let floating = mount_floating(&mut window);
        let focus_id = window.main_focus_id();

        apply(
            &mut window,
            WindowOp::PushMode { focus_id, mode: ModeId::new(OTHER_WIDGET_ALT_MODE_ID) },
        );
        assert!(is_mounted(&window, floating));
        assert!(live_floating_ids(&window).is_empty());

        apply(&mut window, WindowOp::PopMode { focus_id });
        assert_eq!(live_floating_ids(&window), vec![floating.widget_id()]);
    }

    #[test]
    fn a_floating_attachment_closes_when_its_host_leaves_its_mode() {
        let mut window = make_window();
        let floating = mount_floating(&mut window);

        let focus_id = window.main_focus_id();
        apply(
            &mut window,
            WindowOp::SetMode { focus_id, mode: ModeId::new(OTHER_WIDGET_ALT_MODE_ID) },
        );

        assert!(!is_mounted(&window, floating));
        assert!(!window.is_attached_widget(floating));
    }

    #[test]
    fn a_floating_attachment_is_quiet_the_moment_its_host_loses_focus() {
        let mut window = make_window();
        let docked = WidgetId::from_raw(4545);
        dock_other_widget(&mut window, docked);
        mount_floating(&mut window);

        // Straight to the focus stack, past the op path that prunes.
        window.set_focus_existing(FocusId::new(docked)).expect("docked widget is focusable");

        assert!(live_floating_ids(&window).is_empty());
    }

    #[test]
    fn a_floating_attachment_closes_when_another_widget_takes_focus() {
        let mut window = make_window();
        let docked = WidgetId::from_raw(4545);
        dock_other_widget(&mut window, docked);
        let floating = mount_floating(&mut window);

        apply(&mut window, WindowOp::SetFocus { focus_id: FocusId::new(docked) });

        assert!(!is_mounted(&window, floating), "a picker over the editor closes its list");
    }

    #[test]
    fn a_floating_attachment_for_a_host_that_has_moved_on_is_not_mounted() {
        let mut window = make_window();
        let host = window.focused_widget();
        window.push_mode_for(host.id, ModeId::new(OTHER_WIDGET_ALT_MODE_ID)).unwrap();

        let floating = FocusId::new(WidgetId::fresh());
        let attached = Attached::floating(
            host.id,
            host.mode,
            Lifetime::WhileFocusedInMode,
            floating.widget_id(),
        );
        let entry = FloatingFocusEntry::new::<Widget2Mode>(Widget2);
        let mounted = window.attach_floating(attached, entry.into(), 10);

        assert!(!mounted);
        assert!(!is_mounted(&window, floating));
        assert!(!window.is_attached_widget(floating));
    }

    #[test]
    fn a_floating_attachment_cannot_take_focus() {
        let mut window = make_window();
        let main = window.focused_widget();
        let floating = mount_floating(&mut window);

        let focused = window.set_focus_existing(floating);

        assert!(matches!(focused, Err(WindowError::AttachedFocus { .. })), "got {focused:?}");
        assert_eq!(window.focused_widget(), main);
    }

    #[test]
    fn nothing_attaches_to_a_floating_attachment() {
        let mut window = make_window();
        let floating = mount_floating(&mut window);

        let attached = Attached::state(
            AttachmentId::next(),
            floating,
            ModeId::new(WIDGET2_MODE),
            Lifetime::UntilDetached,
            Tally(0),
        );

        assert!(!window.attach(attached), "it never takes focus, so its keys would never fire");
        assert_eq!(window.detached_states.len(), 1, "a refused state still gets its `detached`");
    }

    #[test]
    fn a_click_on_a_floating_attachment_reaches_it_without_focusing_it() {
        let mut window = make_window();
        let main = window.focused_widget();
        let floating = mount_floating(&mut window);
        let area = Rect::new(0, 0, 4, 1);
        window.on_screen.placed.push(Placed { id: floating.widget_id(), area, floating: true });

        assert_eq!(window.input_target(&click_at(1, 0)), Some(floating));
        assert_eq!(window.focused_widget(), main);
    }

    #[test]
    fn a_click_that_moves_focus_closes_the_floating_attachment() {
        let mut window = make_window();
        let docked = WidgetId::from_raw(4545);
        dock_other_widget(&mut window, docked);
        let floating = mount_floating(&mut window);
        let area = Rect::new(0, 10, 10, 1);
        window.on_screen.placed.push(Placed { id: docked, area, floating: false });

        window.input_target(&click_at(1, 10));

        assert!(!is_mounted(&window, floating));
    }

    #[test]
    fn a_removed_floating_attachment_takes_its_keys_with_it() {
        let mut window = make_window();
        let floating = mount_floating(&mut window);

        assert!(window.remove_widget(floating.widget_id()));

        assert!(live_floating_ids(&window).is_empty());
        assert!(!window.is_attached_widget(floating));
    }

    #[test]
    fn a_floating_attachment_closes_with_its_host() {
        let mut window = make_window();
        let docked = WidgetId::from_raw(4545);
        dock_other_widget(&mut window, docked);
        window.set_focus_existing(FocusId::new(docked)).expect("docked widget is focusable");
        let floating = mount_floating(&mut window);

        apply(&mut window, WindowOp::RemoveWidget { widget_id: docked });

        assert!(!is_mounted(&window, floating));
    }

    #[test]
    fn a_floating_attachment_closes_when_its_host_is_replaced() {
        let mut window = make_window();
        let floating = mount_floating(&mut window);

        let focus_id = FocusId::new(WidgetId::fresh());
        let widget = FocusEntry::new::<OtherWidgetMode>(OtherWidget);
        apply(&mut window, WindowOp::SetMain { focus_id, widget });

        assert!(!is_mounted(&window, floating), "a new buffer does not inherit the old one's list");
    }

    #[test]
    fn a_state_attached_in_a_mode_survives_a_push_and_comes_off_when_its_mode_is_popped() {
        let mut window = make_window();
        let focus_id = window.main_focus_id();
        apply(
            &mut window,
            WindowOp::PushMode { focus_id, mode: ModeId::new(OTHER_WIDGET_ALT_MODE_ID) },
        );
        let id = attach_tally(&mut window, Lifetime::WhileInMode);

        apply(
            &mut window,
            WindowOp::PushMode { focus_id, mode: ModeId::new(OTHER_WIDGET_MODE_ID) },
        );
        assert!(is_attached(&window, id), "a pushed mode quiets it");
        assert!(live_ids(&window).is_empty());

        apply(&mut window, WindowOp::PopMode { focus_id });
        assert_eq!(live_ids(&window), vec![id]);

        apply(&mut window, WindowOp::PopMode { focus_id });
        assert!(!is_attached(&window, id));
        assert_eq!(window.detached_states.len(), 1, "its state waits for `detached`");
    }

    #[test]
    fn setting_a_mode_ends_an_attachment_made_in_it_even_when_it_is_the_same_mode() {
        let mut window = make_window();
        let focus_id = window.main_focus_id();
        let paused = attach_tally(&mut window, Lifetime::WhileInMode);
        apply(
            &mut window,
            WindowOp::PushMode { focus_id, mode: ModeId::new(OTHER_WIDGET_ALT_MODE_ID) },
        );

        apply(&mut window, WindowOp::SetMode { focus_id, mode: ModeId::new(OTHER_WIDGET_MODE_ID) });
        assert!(!is_attached(&window, paused), "a set back to its mode does not revive it");

        let live = attach_tally(&mut window, Lifetime::WhileInMode);
        apply(&mut window, WindowOp::SetMode { focus_id, mode: ModeId::new(OTHER_WIDGET_MODE_ID) });
        assert!(!is_attached(&window, live));
        assert_eq!(window.detached_states.len(), 2);
    }

    #[test]
    fn a_state_attached_in_a_mode_outlives_focus_and_one_attached_while_focused_does_not() {
        let mut window = make_window();
        let docked = WidgetId::from_raw(4545);
        dock_other_widget(&mut window, docked);
        let in_mode = attach_tally(&mut window, Lifetime::WhileInMode);
        let focused = attach_tally(&mut window, Lifetime::WhileFocusedInMode);

        apply(&mut window, WindowOp::SetFocus { focus_id: FocusId::new(docked) });

        assert!(is_attached(&window, in_mode));
        assert!(!is_attached(&window, focused));
        let focus_id = window.main_focus_id();
        apply(&mut window, WindowOp::SetFocus { focus_id });
        assert_eq!(live_ids(&window), vec![in_mode], "live again once its host has focus back");
    }

    #[test]
    fn a_state_attached_until_detached_is_live_in_every_mode_until_its_host_goes() {
        let mut window = make_window();
        let docked = WidgetId::from_raw(4545);
        dock_other_widget(&mut window, docked);
        window.set_focus_existing(FocusId::new(docked)).expect("docked widget is focusable");
        let host = window.focused_widget();
        let id = AttachmentId::next();
        let attached = Attached::state(id, host.id, host.mode, Lifetime::UntilDetached, Tally(0));
        assert!(window.attach(attached));

        let focus_id = host.id;
        apply(
            &mut window,
            WindowOp::SetMode { focus_id, mode: ModeId::new(OTHER_WIDGET_ALT_MODE_ID) },
        );
        assert_eq!(live_ids(&window), vec![id]);

        apply(&mut window, WindowOp::RemoveWidget { widget_id: docked });
        assert!(!is_attached(&window, id));
        assert_eq!(window.detached_states.len(), 1);
    }

    #[test]
    fn only_a_mode_bound_attachment_is_dropped_for_a_host_that_has_changed_mode() {
        let mut window = make_window();
        let host = window.main_widget_info();
        window.set_mode_for(host.id, ModeId::new(OTHER_WIDGET_ALT_MODE_ID)).unwrap();

        let attach = |lifetime| {
            Attached::state(AttachmentId::next(), host.id, host.mode, lifetime, Tally(0))
        };

        assert!(!window.attach(attach(Lifetime::WhileInMode)));
        assert!(window.attach(attach(Lifetime::UntilDetached)));
    }

    #[test]
    fn the_newest_attachment_lies_on_top() {
        let mut window = make_window();
        let older = attach_tally(&mut window, Lifetime::WhileInMode);
        let floating = mount_floating(&mut window);
        let newer = attach_tally(&mut window, Lifetime::WhileInMode);

        let order: Vec<AttachmentId> = window.live_attachments().map(|it| it.id).collect();

        assert_eq!(order.len(), 3);
        assert_eq!((order[0], order[2]), (older, newer));
        assert_eq!(window.attachments[1].floating_widget(), Some(floating.widget_id()));
    }

    #[test]
    fn a_handle_reaches_and_detaches_its_attachment() {
        let mut window = make_window();
        let id = attach_tally(&mut window, Lifetime::UntilDetached);

        let f: crate::window::commands::ReachFn = Box::new(|any| {
            any.downcast_mut::<Tally>().expect("a tally").0 += 1;
        });
        apply(&mut window, WindowOp::WithAttachment { id, f });
        assert_eq!(window.attachment::<Tally>(id).map(|tally| tally.0), Some(1));

        apply(&mut window, WindowOp::Detach { id });
        assert!(window.attachment::<Tally>(id).is_none());
        assert_eq!(window.detached_states.len(), 1);
    }

    #[test]
    fn an_attachment_is_readable_while_its_widget_is_in_flight() {
        let mut window = make_window();
        let id = attach_tally(&mut window, Lifetime::WhileInMode);
        let main = window.main_widget_id();

        let seen = lifted(&mut window, main, |ctx| {
            ctx.attachment(crate::attachment::AttachmentHandle::<Tally>::new(id)).is_some()
        });

        assert_eq!(seen, Some(true));
    }

    #[test]
    fn push_and_pop_mode_updates_active_mode() {
        let mut window = make_window();
        let focus_id = window.main_focus_id();

        assert_eq!(window.get_active_mode(), ModeId::new(OTHER_WIDGET_MODE_ID));
        window.push_mode_for(focus_id, ModeId::new(OTHER_WIDGET_ALT_MODE_ID)).unwrap();
        assert_eq!(window.get_active_mode(), ModeId::new(OTHER_WIDGET_ALT_MODE_ID));

        let popped = window.pop_mode_for(focus_id).unwrap();
        assert_eq!(popped, Some(ModeId::new(OTHER_WIDGET_ALT_MODE_ID)));
        assert_eq!(window.get_active_mode(), ModeId::new(OTHER_WIDGET_MODE_ID));
    }

    fn recorded_window() -> (Window, Arc<crate::test::runtime::Recorder>) {
        let recorder = Arc::new(crate::test::runtime::Recorder::default());
        let window = Window::new(
            100,
            40,
            FocusEntry::new::<OtherWidgetMode>(OtherWidget),
            recorder.clone(),
            None,
            None,
            ClientEnv::default(),
            test_env(),
        );
        (window, recorder)
    }

    #[test]
    fn a_push_a_set_and_a_pop_each_announce_the_mode_they_leave_and_enter() {
        let (mut window, recorder) = recorded_window();
        let focus_id = window.main_focus_id();
        let (base, alt) =
            (ModeId::new(OTHER_WIDGET_MODE_ID), ModeId::new(OTHER_WIDGET_ALT_MODE_ID));

        window.push_mode_for(focus_id, alt).unwrap();
        window.pop_mode_for(focus_id).unwrap();
        window.set_mode_for(focus_id, alt).unwrap();

        let change = |from, to| ModeChange::new(window.id, focus_id.widget_id(), from, to);
        let announced = recorder.take_events::<ModeChanged>();
        assert_eq!(announced, [change(base, alt), change(alt, base), change(base, alt)]);
    }

    #[test]
    fn a_mode_change_is_announced_in_its_window() {
        let (mut window, recorder) = recorded_window();
        let focus_id = window.main_focus_id();

        window.push_mode_for(focus_id, ModeId::new(OTHER_WIDGET_ALT_MODE_ID)).unwrap();

        let events = recorder.take();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].window(), Some(window.id));
    }

    #[test]
    fn a_transition_that_leaves_the_mode_as_it_was_announces_nothing() {
        let (mut window, recorder) = recorded_window();
        let focus_id = window.main_focus_id();
        let base = ModeId::new(OTHER_WIDGET_MODE_ID);

        window.set_mode_for(focus_id, base).unwrap();
        window.push_mode_for(focus_id, base).unwrap();
        window.pop_mode_for(focus_id).unwrap();
        window.pop_mode_for(focus_id).unwrap();

        assert!(recorder.take_events::<ModeChanged>().is_empty());
    }

    #[test]
    fn pop_mode_at_base_returns_none() {
        let mut window = make_window();
        let focus_id = window.main_focus_id();

        let popped = window.pop_mode_for(focus_id).unwrap();
        assert_eq!(popped, None);
        assert_eq!(window.get_active_mode(), ModeId::new(OTHER_WIDGET_MODE_ID));
    }

    // ----- Event dispatch -----

    /// Main widget whose input handler queues one op: a docked [`Counter`].
    #[derive(Default)]
    struct QueueingWidget;

    impl Renderable for QueueingWidget {
        type Mount = Focus;

        fn render(&self, _area: Rect, _buf: &mut Buffer, _ctx: Ctx<'_, Of<Self>>) {}
    }

    impl Focusable for QueueingWidget {
        fn handle_input(&mut self, _input: &TerminalInput, ctx: &mut CtxMut<'_, Of<Self>>) {
            ctx.add_docked_render_only(Counter::default(), DockPosition::Bottom, 1, 50);
        }
    }

    const QUEUEING_MODE: &str = "test.window.queueing.mode";

    struct QueueingWidgetMode;
    impl crate::mode::Mode for QueueingWidgetMode {
        const ID: &'static str = QUEUEING_MODE;
        const TITLE: &'static str = "Queueing";
        const DESCRIPTION: &'static str = "Mode for the op-queueing test widget.";
        type Widget = QueueingWidget;
    }

    register_mode!(QueueingWidgetMode);

    /// A listener that always fails, standing in for any handler that returns
    /// `Err` after the input phase has already queued its ops.
    struct FailingListener;

    impl RunnableEventListener for FailingListener {
        fn handle_event(
            &self,
            _widget: Taken<'_>,
            event_type: TypeId,
            _payload: &(dyn Any + Send + Sync),
        ) -> Result<(), EventListenerError> {
            Err(EventListenerError::HandlerFailed {
                event_type,
                source: anyhow::anyhow!("listener failed"),
                location: snafu::location!(),
            })
        }
    }

    /// A `RuntimeEnv` with empty registries. Built once — `GlobalRuntime::new`
    /// loads the theme and language config from disk.
    fn test_env() -> &'static RuntimeEnv {
        static ENV: OnceLock<RuntimeEnv> = OnceLock::new();
        ENV.get_or_init(|| crate::test::runtime::env(EditorConfig::default()))
    }

    /// A key event, which `input_target` routes to the focused widget without
    /// consulting the widget rects.
    fn key_event(window_id: WindowId) -> AnyEvent {
        AnyEvent::new_in::<TerminalEvent>(
            window_id,
            TerminalInputEvent {
                window_id,
                input: crossterm::event::Event::Key(KeyEvent::new(
                    crossterm::event::KeyCode::Char('a'),
                    crossterm::event::KeyModifiers::NONE,
                )),
            },
        )
    }

    fn window_with_queueing_main() -> Window {
        Window::new(
            100,
            40,
            FocusEntry::new::<QueueingWidgetMode>(QueueingWidget),
            Arc::new(NoopDispatchSink),
            None,
            None,
            ClientEnv::default(),
            test_env(),
        )
    }

    fn counters(window: &Window) -> usize {
        read(window, |ctx| ctx.read_all::<Counter>().count())
    }

    #[test]
    fn dispatch_applies_queued_ops() {
        let mut window = window_with_queueing_main();
        let env = test_env();
        let dispatch = DispatchBus::new(Arc::new(NoopDispatchSink));

        let event = key_event(window.id);
        let (dispatched, ops) =
            window.dispatch_widget_event(&event, &CtxFactory::new(env, &dispatch, &NoWindows));
        assert!(dispatched.expect("no handler failed"), "the main widget took the key");
        apply_own(&mut window, ops, env);
        assert_eq!(counters(&window), 1, "the input handler's op applied");
    }

    #[test]
    fn a_failing_listener_does_not_discard_queued_ops() {
        // The input handler mutated its widget through `&mut` before queueing, and
        // that edit cannot be rolled back — so dropping its ops would leave the
        // event half applied.
        let mut window = window_with_queueing_main();
        let env = test_env();
        let dispatch = DispatchBus::new(Arc::new(NoopDispatchSink));

        let main_id = window.main_widget_id();
        window.register_listener(TypeId::of::<TerminalEvent>(), main_id, Box::new(FailingListener));

        let event = key_event(window.id);
        let (dispatched, ops) =
            window.dispatch_widget_event(&event, &CtxFactory::new(env, &dispatch, &NoWindows));
        let Err(err) = dispatched else { panic!("the listener failed") };
        assert!(matches!(err, WindowEventDispatchError::Listener { .. }), "and is reported: {err}");
        apply_own(&mut window, ops, env);
        assert_eq!(counters(&window), 1, "but the queued op still applied");
    }

    /// Stands in for the runtime's window map.
    struct Lookup<'a>(Vec<&'a Window>);

    impl WindowLookup for Lookup<'_> {
        fn window(&self, window_id: WindowId) -> Option<&Window> {
            self.0.iter().copied().find(|window| window.id == window_id)
        }
    }

    #[test]
    fn a_picker_uses_its_origin_project_while_that_window_is_open() {
        let mut origin = make_window();
        origin.active_root = "/project".into();
        let mut picker = make_window();
        picker.active_root = "/elsewhere".into();
        picker.origin = OriginContext::new(origin.id, None);
        let bus = DispatchBus::new(Arc::new(NoopDispatchSink));
        for (windows, expected) in
            [(vec![&origin], &origin.active_root), (vec![], &picker.active_root)]
        {
            let lookup = Lookup(windows);
            let factory = CtxFactory::new(test_env(), &bus, &lookup);
            factory.in_window(&picker, |ctx| assert_eq!(ctx.origin_root(), expected));
        }
    }

    #[test]
    fn a_picker_opens_panes_from_its_origin_while_that_window_is_open() {
        let mut origin = make_window();
        origin.client_env = ClientEnv::from_iter([("REX_BLOCK", "block:editor")]);
        let mut picker = make_window();
        picker.client_env = ClientEnv::from_iter([("REX_BLOCK", "block:float")]);
        picker.origin = OriginContext::new(origin.id, None);
        let multiplexer = Arc::new(RecordingMultiplexer::default());
        let env = env_with_multiplexer(EditorConfig::default(), multiplexer.clone());
        let bus = DispatchBus::new(Arc::new(NoopDispatchSink));
        for windows in [vec![&origin], vec![]] {
            let lookup = Lookup(windows);
            CtxFactory::new(&env, &bus, &lookup).in_window(&picker, |ctx| {
                Command::new("kdc").run_in_pane(ctx.read_only(), LaunchMode::NewPane).unwrap();
            });
        }

        let opened_from: Vec<_> =
            multiplexer.panes().into_iter().map(|pane| pane.client_env).collect();
        assert_eq!(opened_from, [origin.client_env, picker.client_env]);
    }

    fn any_char() -> KeyClaim {
        let outcome =
            WidgetActionOutcome::<Editor>::read_char(|_, _, _| Ok(WidgetActionOutcome::done()));
        outcome.into_claim().expect("it waits for a key")
    }

    #[test]
    fn a_claim_waits_while_focus_is_away_and_ends_at_a_key_typed_there() {
        let mut window = make_window();
        let main = window.focused_widget().id();
        let action = ActionId::new("test.claim");
        window.claim_key(main, action, any_char());
        assert_eq!(window.claiming_action(), Some(action));

        for typed in [false, true] {
            let focus_id = FocusId::new(WidgetId::fresh());
            let widget = FloatingFocusEntry::new::<Widget2Mode>(Widget2);
            apply(&mut window, WindowOp::AddFloatingFocus { focus_id, widget, z_index: 10 });
            apply(&mut window, WindowOp::SetFocus { focus_id });
            assert_eq!(window.claiming_action(), None, "the float takes the keys");

            if typed {
                let key = KeyChord::from('x');
                let event = CrosstermEvent::Key(key.to_crossterm());
                let mode = window.focused_widget().mode();
                window.on_key(Some(key), event, &KeymapTrie::default(), mode, false);
            }
            apply(&mut window, WindowOp::RemoveWidget { widget_id: focus_id.widget_id() });
            assert_eq!(window.claiming_action().is_some(), !typed);
        }
    }

    #[test]
    fn a_claim_starts_from_the_keys_that_fired_it_and_no_others() {
        let mut window = make_window();
        let main = window.focused_widget().id();
        let typed_so_far = |window: &mut Window| {
            window.claim_key(main, ActionId::new("test.claim"), any_char());
            window.take_claim().expect("just made").keys
        };
        let mut keymaps = KeymapRegistry::new();
        let layer = keymaps.push_layer(LayerId::new("test"), 0);
        layer.bind::<OtherWidgetMode>().func(|_| Ok(())).keys("z z");
        let trie = window.keymap(&keymaps);
        let key = KeyChord::from('z');
        let event = CrosstermEvent::Key(key.to_crossterm());
        window.on_key(Some(key), event, &trie, window.focused_widget().mode(), false);
        assert!(typed_so_far(&mut window).is_empty(), "`z` is unfinished, and fired nothing");

        let fired = PendingKeysSnapshot::new(vec![KeyChord::from('m')], NonZeroUsize::new(3));
        window.set_keys_in_flight(Some(fired.clone()));
        assert_eq!(typed_so_far(&mut window), fired);
    }

    #[test]
    fn every_window_answers_with_its_own_pending_keys() {
        let mut typing = make_window();
        let idle = make_window();
        let idle_id = idle.id;
        typing.set_keys_in_flight(Some(PendingKeysSnapshot {
            keys: Vec::new(),
            count: NonZeroUsize::new(3),
        }));

        let env = test_env();
        let bus = DispatchBus::new(Arc::new(NoopDispatchSink));
        // Held aside by the runner for the call, so it answers from its own borrow.
        let lookup = Lookup(vec![&idle]);
        let factory = CtxFactory::new(env, &bus, &lookup);

        let ((own, other), _ops) = factory.in_window(&typing, |ctx| {
            (
                ctx.pending_keys().count,
                ctx.window_by_id(idle_id).expect("open").pending_keys().count,
            )
        });

        assert_eq!(own, NonZeroUsize::new(3), "the window whose keys fired it");
        assert_eq!(other, None, "and not every window it asks about");
    }

    #[test]
    fn a_handler_with_no_window_of_its_own_writes_into_a_named_one() {
        let mut window = make_window();
        let window_id = window.id;
        let env = test_env();
        let bus = DispatchBus::new(Arc::new(NoopDispatchSink));

        let ((), ops) = {
            let lookup = Lookup(vec![&window]);
            CtxFactory::new(env, &bus, &lookup).windowless(|ctx| {
                let mut target = ctx.window_by_id_mut(window_id).expect("the window is open");
                target.add_docked_render_only(Counter::default(), DockPosition::Bottom, 1, 1);
            })
        };

        assert_eq!(ops.len(), 1, "one queued write");
        assert_eq!(ops[0].0, window_id, "tagged with the window it is for");

        apply_own(&mut window, ops, env);
        assert_eq!(counters(&window), 1, "and it landed there");
    }

    #[test]
    fn a_window_that_has_closed_cannot_be_written_into() {
        let window = make_window();
        let env = test_env();
        let bus = DispatchBus::new(Arc::new(NoopDispatchSink));

        // The lookup is what the runtime still holds; this window is not in it.
        let lookup = Lookup(Vec::new());
        let (found, ops) = CtxFactory::new(env, &bus, &lookup)
            .windowless(|ctx| ctx.window_by_id_mut(window.id).is_some());

        assert!(!found, "nothing to write into");
        assert!(ops.is_empty(), "and nothing queued");
    }

    #[test]
    fn writes_for_two_windows_are_kept_apart() {
        let first = make_window();
        let second = make_window();
        assert_ne!(first.id, second.id, "two windows");
        let env = test_env();
        let bus = DispatchBus::new(Arc::new(NoopDispatchSink));

        let lookup = Lookup(vec![&first, &second]);

        let ((), ops) = CtxFactory::new(env, &bus, &lookup).windowless(|ctx| {
            let mut dock = |id: WindowId, priority: u8| {
                ctx.window_by_id_mut(id).expect("open").add_docked_render_only(
                    Counter::default(),
                    DockPosition::Bottom,
                    1,
                    priority,
                );
            };
            dock(first.id, 1);
            dock(second.id, 1);
            dock(second.id, 2);
        });

        assert_eq!(ops.iter().filter(|(id, _)| *id == first.id).count(), 1);
        assert_eq!(ops.iter().filter(|(id, _)| *id == second.id).count(), 2);
    }

    #[test]
    fn a_handler_reaches_its_own_window_while_the_runtime_holds_it_aside() {
        // The runtime holds this window aside, so the lookup cannot answer for it.
        let window = make_window();
        let window_id = window.id;
        let env = test_env();
        let dispatch = DispatchBus::new(Arc::new(NoopDispatchSink));

        let lookup = Lookup(Vec::new());

        let factory = CtxFactory::new(env, &dispatch, &lookup);
        let (answered, _ops) = factory.in_window(&window, |ctx| {
            ctx.window_by_id(window_id).map(|window| window.focused_widget().id())
        });

        assert_eq!(
            answered,
            Some(window.focused_widget().id()),
            "its own window, even though the lookup does not hold it"
        );
    }

    /// Counts the events sent through it.
    #[derive(Default)]
    struct CountingSink(std::sync::atomic::AtomicUsize);

    impl crate::dispatch::DispatchSink for CountingSink {
        fn dispatch(&self, message: crate::dispatch::DispatchMessage) {
            if matches!(message, crate::dispatch::DispatchMessage::Event(_)) {
                self.0.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            }
        }
    }

    /// Opens `path` at `line` in `window` the way `OpenFile` does, returning the buffer it shows.
    fn open(
        window: &mut Window,
        sink: &Arc<CountingSink>,
        path: &std::path::Path,
        line: usize,
    ) -> BufferHandle {
        let env = test_env();
        let dispatch = DispatchBus::new(Arc::clone(sink) as Arc<dyn crate::dispatch::DispatchSink>);
        let lookup = Lookup(Vec::new());
        let factory = CtxFactory::new(env, &dispatch, &lookup);
        let url = url::Url::from_file_path(path).expect("absolute");
        let (opened, ops) = factory.in_window(window, |ctx| {
            crate::context::buffers::open_buffer_from_url_at(ctx, url, Some(line), None)
        });
        let ops = ops.into_iter().filter(|(id, _)| *id == window.id).map(|(_, op)| op).collect();
        window.apply_window_ops(ops, env).expect("ops apply");
        opened.expect("opened")
    }

    /// A scratch file holding `text`, removed when the guard drops.
    fn scratch_file(text: &str) -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().expect("scratch dir");
        let path = dir.path().join("main.rs");
        std::fs::write(&path, text).expect("write");
        (dir, path)
    }

    /// A second window, or the first again, opening a file that is open shows the buffer holding
    /// it: reading the file again would leave two copies to drift apart.
    #[test]
    fn opening_an_open_file_shows_the_buffer_already_holding_it() {
        let (dir, path) = scratch_file("fn main() {}\nfn other() {}\n");
        let link = dir.path().join("link.rs");
        std::os::unix::fs::symlink(&path, &link).expect("symlink");
        let sink = Arc::new(CountingSink::default());
        let (mut first, mut second) = (make_window(), make_window());

        let held = open(&mut first, &sink, &path, 2);
        let again = open(&mut second, &sink, &path, 2);
        let linked = open(&mut first, &sink, &link, 2);

        assert_eq!(again.id(), held.id(), "the second window shares the buffer");
        assert_eq!(linked.id(), held.id(), "the same file through a link");
        assert_eq!(sink.0.load(std::sync::atomic::Ordering::Relaxed), 1, "opened once");
    }

    /// Goto definition, a grep hit or a reference in the file already shown opens it again with a
    /// place to go: the window moves there and keeps the buffer, unsaved edits included.
    #[test]
    fn opening_the_shown_file_at_a_place_moves_there() {
        use crate::selection::Selection;

        let (_dir, path) = scratch_file("fn helper() {}\nfn main() { helper(); }\n");
        let sink = Arc::new(CountingSink::default());
        let mut window = make_window();
        let held = open(&mut window, &sink, &path, 2);
        env_buffer(&held).write().rope.insert(0, "// unsaved\n");

        let again = open(&mut window, &sink, &path, 2);

        assert_eq!(again.id(), held.id(), "the same buffer");
        assert!(env_buffer(&held).read().rope.to_string().starts_with("// unsaved"));
        assert_eq!(editor_mut(&mut window).document.selection(), &Selection::point(11));
    }

    /// Edit a file, open another in the same window, then go back: the edit is still there.
    #[test]
    fn a_file_switched_away_from_keeps_its_buffer_and_edits() {
        let (dir, path) = scratch_file("fn main() {}\n");
        let other = dir.path().join("other.rs");
        std::fs::write(&other, "fn other() {}\n").expect("write");
        let sink = Arc::new(CountingSink::default());
        let mut window = make_window();
        let edited = open(&mut window, &sink, &path, 1);
        edit(editor_mut(&mut window), 0, 0, Some("// unsaved\n"));
        let epoch = env_buffer(&edited).read().history.mutation_epoch();
        let edited_id = edited.id();
        drop(edited);

        drop(open(&mut window, &sink, &other, 1));
        let again = open(&mut window, &sink, &path, 1);

        assert_eq!(again.id(), edited_id, "the same buffer");
        let buffer = env_buffer(&again);
        let buffer = buffer.read();
        assert!(buffer.rope.to_string().starts_with("// unsaved"));
        assert_eq!(buffer.history.mutation_epoch(), epoch, "and its history");
    }

    fn env_buffer(handle: &BufferHandle) -> SharedBuffer {
        test_env().buffers().get_from_handle(handle)
    }

    /// Two windows showing one buffer, each with its own editor.
    fn two_windows_on(text: &str) -> (Window, Window) {
        let env = test_env();
        let buffer = crate::buffer::core::Buffer::builder()
            .from_rope("follow-test", ropey::Rope::from_str(text))
            .build()
            .expect("memory buffer");
        let handle = env.buffers().insert(buffer);
        let buffer = env.buffers().get_from_handle(&handle);
        let open = |handle: BufferHandle| {
            Window::new_with_active_buffer(
                80,
                24,
                buffer.clone(),
                handle,
                Arc::new(NoopDispatchSink),
                None,
                None,
                ClientEnv::default(),
                env,
            )
        };
        (open(handle.clone()), open(handle))
    }

    fn editor_mut(window: &mut Window) -> &mut Editor {
        let main_id = window.main_widget_id();
        window.widget_any_mut(main_id).and_then(|any| any.downcast_mut::<Editor>()).expect("editor")
    }

    /// `editor` changes `from..to` of its buffer to `text`; returns what the buffer announces.
    fn edit(editor: &mut Editor, from: usize, to: usize, text: Option<&str>) -> Vec<BufferEdit> {
        let txn = {
            let buffer = editor.document.buffer.read();
            crate::transaction::Transaction::change(
                &buffer.rope,
                [(from, to, text.map(Into::into))].into_iter(),
            )
        };
        assert!(editor.apply_change(txn, &test_env().live_config().load().runtime));
        editor.document.buffer.write().take_pending_edits()
    }

    #[test]
    fn a_sibling_view_survives_a_shrink_past_its_cursor() {
        use crate::selection::Range;
        use crate::selection::Selection;

        let (mut a, mut b) = two_windows_on("hello world");
        editor_mut(&mut a).set_selection(Selection::point(8));
        editor_mut(&mut b).set_selection(Selection::single(10, 11));

        let edits = edit(editor_mut(&mut a), 0, 8, None);
        assert_eq!(editor_mut(&mut a).document.selection().primary(), Range::point(0));
        assert!(!a.follow_edits(&edits), "the author's editor moved itself");
        assert!(b.follow_edits(&edits));

        assert_eq!(editor_mut(&mut a).document.selection().primary(), Range::point(0));
        let b = editor_mut(&mut b);
        let rope = b.document.buffer.read().rope.clone();
        assert_eq!(rope.to_string(), "rld");
        assert_eq!(
            b.document.selection().primary().cursor(rope.slice(..)),
            2,
            "still on the `d`, read against the shorter text"
        );
    }

    #[test]
    fn a_sibling_cursor_never_lands_inside_a_grapheme() {
        use crate::graphemes::ensure_grapheme_boundary_prev;
        use crate::selection::Selection;

        let (mut a, mut b) = two_windows_on("abc");
        editor_mut(&mut b).set_selection(Selection::point(1));

        // Two chars for two chars: mapping keeps the cursor's offset, between `e` and its accent.
        assert!(b.follow_edits(&edit(editor_mut(&mut a), 0, 2, Some("e\u{301}"))));

        let b = editor_mut(&mut b);
        let rope = b.document.buffer.read().rope.clone();
        let head = b.document.selection().primary().head;
        let boundary = ensure_grapheme_boundary_prev(rope.slice(..), head);
        assert_eq!(head, boundary, "the cursor splits `e\u{301}`");
    }

    #[test]
    fn a_sibling_view_anchor_follows_an_edit_above_it() {
        use crate::tui::widget::document::ViewPosition;

        let (mut a, mut b) = two_windows_on("one\ntwo\nthree\n");
        let view = ViewPosition { anchor: 8, ..ViewPosition::default() };
        editor_mut(&mut b).document.set_view(view);

        assert!(b.follow_edits(&edit(editor_mut(&mut a), 0, 0, Some("zero\n"))));

        assert_eq!(
            editor_mut(&mut b).document.saved_view().anchor,
            13,
            "the view still starts at `three`"
        );
    }
}
