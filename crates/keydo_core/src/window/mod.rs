mod claim;
mod commands;
mod cursor;
mod detach;
pub mod handle;
pub mod listener;
mod pending_keys;

use std::any::TypeId;
use std::cell::LazyCell;
use std::path::PathBuf;
use std::sync::Arc;

use ahash::AHashMap;
use ahash::RandomState;
pub(crate) use claim::ActiveClaim;
pub(crate) use commands::ReachFn;
pub(crate) use commands::WindowOp;
pub use cursor::CursorRenderInfo;
pub use cursor::PrimaryCursor;
use detach::DetachedWidget;
use handle::ActiveWidget;
use indexmap::IndexMap;
use keydo_stdx::error::with_causes;
use keydo_types::BufferId;
use keydo_types::ClientEnv;
use keydo_types::WindowId;
use listener::EventListenerError;
use listener::RunnableEventListener;
use nonempty::NonEmpty;
use parking_lot::RwLock;
pub(crate) use pending_keys::KeyOutcome;
use pending_keys::PendingKeys;
pub use pending_keys::PendingKeysSnapshot;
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
use snafu::Snafu;
use snafu::ensure;
use snafu::location;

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
use crate::buffer::events::BufferEdit;
use crate::buffer::events::BufferFocused;
use crate::buffer::events::BufferUnfocused;
use crate::buffer::shared::SharedBuffer;
use crate::buffer::store::BufferHandle;
use crate::context::EngineEnv;
use crate::context::Global;
use crate::context::InWindow;
use crate::context::Own;
use crate::context::Pass;
use crate::context::Rt;
use crate::context::WindowAt;
use crate::context::factory::CtxFactory;
use crate::dispatch::ClientAction;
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
use crate::selection::Selection;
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

/// How many settle passes run in a row before a settle that never stops writing is given up on.
pub(crate) const SETTLE_PASSES: usize = 4;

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
    #[snafu(display("The widget {widget_id} is not open"))]
    #[non_exhaustive]
    MissingFocusWidget {
        #[snafu(implicit)]
        location: Location,
        widget_id: WidgetId,
    },

    #[snafu(display("The widget {widget_id} is attached to another and never takes focus"))]
    #[non_exhaustive]
    AttachedFocus {
        #[snafu(implicit)]
        location: Location,
        widget_id: WidgetId,
    },
}

#[derive(Debug, Snafu)]
#[snafu(visibility(pub(crate)))]
#[non_exhaustive]
pub enum WindowCommandError {
    #[snafu(display("Could not set the active buffer {buffer_id}"))]
    #[non_exhaustive]
    SetActiveBuffer {
        #[snafu(implicit)]
        location: Location,
        buffer_id: BufferId,
        source: WindowError,
    },

    #[snafu(display("Could not apply the mode transition"))]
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
    #[snafu(transparent)]
    #[non_exhaustive]
    Listener { source: EventListenerError },

    #[snafu(display("Could not apply the window's commands"))]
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
    docked_widgets: IndexMap<WidgetId, Option<DockedWidget>, RandomState>,
    floating_widgets: IndexMap<WidgetId, Option<FloatingWidget>, RandomState>,
    main_widget: (FocusId, Option<FocusEntry>),
    /// The currently-detached widget, or `None` when nothing is out.
    detached: Option<DetachedWidget>,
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

    pub(crate) fn set_size(&mut self, width: u16, height: u16) {
        self.width = width;
        self.height = height;
    }

    /// Whether the terminal this window is drawn in has focus, as far as it has said: a terminal
    /// that does not report focus leaves it `true`.
    pub fn is_active(&self) -> bool {
        self.active
    }

    pub(crate) fn set_active(&mut self, active: bool) {
        self.active = active;
    }

    /// The buffer the main editor shows, if one does.
    pub fn active_buffer_id(&self) -> Option<BufferId> {
        self.active_buffer_handle.as_ref().map(BufferHandle::id)
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        width: u16,
        height: u16,
        main_widget: FocusEntry,
        dispatch_sink: Arc<dyn DispatchSink>,
        origin_window_id: Option<WindowId>,
        origin_active_widget: Option<ActiveWidget>,
        client_env: ClientEnv,
        env: &EngineEnv,
    ) -> Self {
        let widget_id = WidgetId::fresh();
        let focus_id = FocusId::new(widget_id);
        let id = WindowId::new(rand::random());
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

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new_with_active_buffer(
        width: u16,
        height: u16,
        buffer: SharedBuffer,
        buffer_handle: BufferHandle,
        dispatch_sink: Arc<dyn DispatchSink>,
        origin_window_id: Option<WindowId>,
        origin_active_widget: Option<ActiveWidget>,
        client_env: ClientEnv,
        env: &EngineEnv,
    ) -> Self {
        let id = WindowId::new(rand::random());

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
    pub(crate) fn dispatch_widget_event(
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
                listener.handle_event(widget, &*event.payload)
            }) else {
                continue;
            };
            heard = true;
            all_ops.extend(ops);
            outcome?;
        }
        Ok(heard)
    }

    pub(crate) fn apply_window_ops(
        &mut self,
        ops: Vec<WindowOp>,
        env: &EngineEnv,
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
                        tracing::error!("Could not move focus: {}", with_causes(&err));
                    }
                }
                WindowOp::PushMode { focus_id, mode, .. } => {
                    if let Err(err) = self.push_mode_for(focus_id, mode) {
                        tracing::error!("Could not push the mode {mode}: {}", with_causes(&err));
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
                        tracing::error!("Could not set the mode {mode}: {}", with_causes(&err));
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
                        tracing::error!("Could not pop a mode: {}", with_causes(&err));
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
                        tracing::error!("Could not set active buffer: {}", with_causes(&err));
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
                        tracing::error!(
                            "Could not set active buffer with selection: {}",
                            with_causes(&err)
                        );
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

    pub(crate) fn add_docked_widget_with_id(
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
    pub(crate) fn detach_all(&mut self) {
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
    pub(crate) fn keymap(&self, keymaps: &KeymapRegistry) -> KeymapTrie {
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
    pub(crate) fn newest_live_attachment(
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
    pub(crate) fn run_detached(&mut self, factory: &CtxFactory<'_>) -> Vec<(WindowId, WindowOp)> {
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
                .dispatch_client_action_in(self.id, ClientAction::CloseWindow { id: self.id });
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
    pub(crate) fn settle_widgets(&mut self, factory: &CtxFactory<'_>) -> Vec<(WindowId, WindowOp)> {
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
    pub(crate) fn follow_edits(&mut self, edits: &[BufferEdit]) -> bool {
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
    pub(crate) fn key_continuations(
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
    pub(crate) fn claim_key(&mut self, claimant: WidgetId, action: ActionId, claim: KeyClaim) {
        let keys = self.pending_keys.fired().cloned().unwrap_or_default();
        self.claim = Some(ActiveClaim { claimant, action, keys, claim });
    }

    /// The action that the next key goes to, and not to the keymap.
    pub(crate) fn claiming_action(&self) -> Option<ActionId> {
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
            tracing::error!(window = %self.id, "window extensions are already locked for writing");
        }
        guard
    }

    /// The window's plugin state to write, or `None`, logged, while anyone else holds it.
    pub fn write_extensions(&self) -> Option<ExtensionsMut<'_>> {
        let guard = self.extensions.try_write().map(ExtensionsMut);
        if guard.is_none() {
            tracing::error!(window = %self.id, "window extensions are already locked");
        }
        guard
    }

    /// Feeds one key to this window's keymap, `None` for one keydo has no name for; `counts` is
    /// whether the mode takes count prefixes.
    pub(crate) fn on_key(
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
    pub(crate) fn typed_count(&self) -> PendingKeysSnapshot {
        self.pending_keys.typed_count()
    }

    /// Returns what was in effect before, for the caller to put back.
    pub(crate) fn set_keys_in_flight(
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
            widget_name: entry.widget_name(),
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
        env: &EngineEnv,
    ) -> Result<(), WindowError> {
        self.set_active_buffer_inner(buffer, handle, None, env)
    }

    pub(crate) fn set_active_buffer_with_selection(
        &mut self,
        buffer: SharedBuffer,
        handle: BufferHandle,
        selection: Selection,
        env: &EngineEnv,
    ) -> Result<(), WindowError> {
        self.set_active_buffer_inner(buffer, handle, Some(selection), env)
    }

    fn set_active_buffer_inner(
        &mut self,
        buffer: SharedBuffer,
        handle: BufferHandle,
        selection: Option<Selection>,
        env: &EngineEnv,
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
    pub(crate) fn record_leaving(&self, env: &EngineEnv) {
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
    pub(crate) fn follow_retarget(
        &mut self,
        retarget: &crate::buffer::events::Retarget,
        env: &EngineEnv,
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
mod tests;
