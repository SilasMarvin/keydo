use std::any::Any;
use std::any::TypeId;
use std::marker::PhantomData;
use std::sync::Arc;

use ahash::AHashMap;
use ahash::RandomState;
use indexmap::IndexMap;
use parking_lot::RwLock;
use ratatui::layout::Constraint;
use ratatui::layout::Direction;
use ratatui::layout::Layout;
use ratatui::layout::Position;
use ratatui::layout::Rect;
use ratatui::widgets::Clear;
use ratatui::widgets::Paragraph;
use ratatui::widgets::Widget;
use snafu::Location;
use snafu::OptionExt;
use snafu::ResultExt;
use snafu::Snafu;
use snafu::ensure;
use snafu::location;

use crate::buffer::BufferId;
use crate::buffer::BufferMap;
use crate::buffer::ChangedActiveBuffer;
use crate::dispatch::DispatchBus;
use crate::event::Event;
use crate::event::KeydoEvent;
use crate::mode::ModeId;
use crate::runtime::GlobalRuntime;
use crate::server::ServerSnapshot;
use crate::settings::GlobalSettings;
use crate::term::InputResult;
use crate::term::TerminalEvent;
use crate::term::TerminalInput;
use crate::tui::widget::CurrentWidget;
use crate::tui::widget::DockPosition;
use crate::tui::widget::DockedWidget;
use crate::tui::widget::FloatingWidget;
use crate::tui::widget::FocusEntry;
use crate::tui::widget::FocusEntryMut;
use crate::tui::widget::FocusEntryRef;
use crate::tui::widget::Focusable;
use crate::tui::widget::InputContext;
use crate::tui::widget::RenderContext;
use crate::tui::widget::WidgetEntry;
use crate::tui::widget::WidgetId;
use crate::tui::widget::WidgetRenderInfo;
use crate::tui::widget::editor::Editor;
use crate::window::CursorRenderInfo;
use crate::window::PrimaryCursor;
use crate::window::WindowCommand;
use crate::window::WindowSnapshot;
use crate::window::listener::EventListenerError;
use crate::window::listener::RunnableEventListener;

pub type WindowId = u64;

#[derive(Debug, Snafu)]
#[snafu(visibility(pub))]
pub enum WindowError {
    #[snafu(display("No focused widget"))]
    NoFocusedWidget {
        #[snafu(implicit)]
        location: Location,
    },

    #[snafu(display("Focus stack empty"))]
    FocusStackEmpty {
        #[snafu(implicit)]
        location: Location,
    },

    #[snafu(display("Widget {widget_id:?} not found or not focusable"))]
    MissingWidget {
        #[snafu(implicit)]
        location: Location,
        widget_id: WidgetId,
    },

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
    id: WidgetId,
    _marker: PhantomData<T>,
}

impl<T: Focusable> Clone for FocusHandle<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T: Focusable> Copy for FocusHandle<T> {}

impl<T: Focusable> FocusHandle<T> {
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

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct ActiveWidget {
    pub id: WidgetId,
    pub widget_type: TypeId,
    pub mode: ModeId,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct ActiveHandle<T: Focusable> {
    pub handle: FocusHandle<T>,
    pub mode: ModeId,
}

pub struct Window {
    pub id: WindowId,
    pub width: u16,
    pub height: u16,
    pub active_buffer_id: Option<BufferId>,
    pub listeners: AHashMap<TypeId, Vec<(WidgetId, TypeId, Box<dyn RunnableEventListener>)>>,
    pub docked_widgets: IndexMap<WidgetId, DockedWidget, RandomState>,
    pub floating_widgets: IndexMap<WidgetId, FloatingWidget, RandomState>,
    pub main_widget: Option<(WidgetId, WidgetEntry)>,
    pub focus_stack: Vec<WidgetId>,
    pub widget_rects: IndexMap<WidgetId, Rect, RandomState>,
}

impl Window {
    pub fn new(width: u16, height: u16) -> Self {
        Self {
            id: rand::random(),
            width,
            height,
            active_buffer_id: None,
            listeners: AHashMap::default(),
            docked_widgets: IndexMap::default(),
            floating_widgets: IndexMap::default(),
            main_widget: None,
            focus_stack: Vec::new(),
            widget_rects: IndexMap::default(),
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
        buffers: &mut BufferMap,
        settings: &GlobalSettings,
        runtime: Arc<GlobalRuntime>,
        dispatch: &DispatchBus,
        actions: &crate::action::ActionRegistry,
        server_snapshot: ServerSnapshot,
    ) -> Result<(), WindowEventDispatchError> {
        let snapshot = WindowSnapshot::new(self);
        let mut commands = Vec::new();
        let mut ctx = InputContext::new(
            buffers,
            snapshot,
            &mut commands,
            settings,
            runtime,
            dispatch.clone(),
            actions,
            server_snapshot,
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
                // The rust borrow checker forces use to duplicate code here as it wont' allow us
                // to use self.get_keydo_widget_mut
                let widget = if let Some(docked_widget) = self.docked_widgets.get_mut(widget_id) {
                    // Some(AnyWidgetEntryMut::Docked(&mut docked_widget.widget))
                    Some(&mut docked_widget.widget)
                } else if let Some(floating_widget) = self.floating_widgets.get_mut(widget_id) {
                    // Some(AnyWidgetEntryMut::Floating(&mut floating_widget.widget))
                    Some(&mut floating_widget.widget)
                } else if let Some((main_widget_id, main_widget)) = &mut self.main_widget
                    && main_widget_id == widget_id
                {
                    // Some(AnyWidgetEntryMut::Docked(main_widget))
                    Some(main_widget)
                } else {
                    None
                };

                if let Some(widget) = widget {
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
                }
            }
        }

        self.apply_commands(&mut commands, buffers, settings, dispatch).context(ApplyCommandsSnafu)
    }

    pub fn apply_commands(
        &mut self,
        commands: &mut Vec<WindowCommand>,
        buffers: &mut BufferMap,
        settings: &GlobalSettings,
        dispatch: &DispatchBus,
    ) -> Result<(), WindowCommandError> {
        let mut error: Option<WindowCommandError> = None;
        for command in commands.drain(..) {
            match command {
                WindowCommand::AddDockedRender { widget_id, widget, position, size, priority } => {
                    self.add_docked_widget_with_id(
                        widget_id,
                        WidgetEntry::Render(widget),
                        position,
                        size,
                        priority,
                    );
                }
                WindowCommand::AddDockedFocus { widget_id, widget, position, size, priority } => {
                    self.add_docked_widget_with_id(
                        widget_id,
                        WidgetEntry::Focus(widget),
                        position,
                        size,
                        priority,
                    );
                }
                WindowCommand::AddFloatingRender { widget_id, widget, z_index } => {
                    self.add_floating_widget_with_id(widget_id, widget.into(), z_index);
                }
                WindowCommand::AddFloatingFocus { widget_id, widget, z_index } => {
                    self.add_floating_widget_with_id(widget_id, widget.into(), z_index);
                }
                WindowCommand::SetMainRender { widget_id, widget } => {
                    self.set_main_widget(widget_id, WidgetEntry::Render(widget));
                }
                WindowCommand::SetMainFocus { widget_id, widget } => {
                    self.set_main_widget(widget_id, WidgetEntry::Focus(widget));
                }
                WindowCommand::RemoveWidget { widget_id } => {
                    self.remove_widget(widget_id);
                }
                WindowCommand::SetFocus { widget_id } => {
                    let _ = self.set_focus_existing(widget_id);
                }
                WindowCommand::ClearFocus => {
                    self.clear_focus();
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
                WindowCommand::SetActiveBuffer { buffer_id } => {
                    if let Some(buffer) = buffers.get(&buffer_id).cloned() {
                        if let Err(err) = self.set_active_buffer(buffer, dispatch, settings) {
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
                }
            }
        }

        if let Some(error) = error { Err(error) } else { Ok(()) }
    }

    pub fn add_docked_widget_with_id(
        &mut self,
        widget_id: WidgetId,
        widget: WidgetEntry,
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
        widget: WidgetEntry,
        z_index: u8,
    ) -> WidgetId {
        self.floating_widgets.insert(widget_id, FloatingWidget { widget, z_index });
        self.floating_widgets.sort_by_key(|_, v| v.z_index);
        widget_id
    }

    pub fn remove_widget(&mut self, widget_id: WidgetId) -> bool {
        let was_focused = self.focus_stack.last().copied() == Some(widget_id);
        if was_focused {
            tracing::debug!("focus: removing focused widget {widget_id:?}");
            if let Some(mut entry) = self.get_focus_entry_mut(widget_id) {
                tracing::debug!("focus: blurring focused widget {widget_id:?}");
                entry.widget_mut().on_blur();
            }
        }
        let removed = self.docked_widgets.shift_remove(&widget_id).is_some()
            || self.floating_widgets.shift_remove(&widget_id).is_some()
            || self.main_widget.as_ref().is_some_and(|(id, _)| id == &widget_id) && {
                self.main_widget = None;
                self.active_buffer_id = None;
                true
            };
        if removed {
            tracing::debug!("remove_widget: removed widget {widget_id:?}");
            self.focus_stack.retain(|id| *id != widget_id);
            if was_focused {
                tracing::debug!("focus: restoring after removing {widget_id:?}");
                self.restore_focus_from_stack();
            }
        }
        removed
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

    pub fn get_widget_entry_mut<'a>(
        &'a mut self,
        widget_id: WidgetId,
    ) -> Option<&'a mut WidgetEntry> {
        if let Some(docked_widget) = self.docked_widgets.get_mut(&widget_id) {
            Some(&mut docked_widget.widget)
        } else if let Some(floating_widget) = self.floating_widgets.get_mut(&widget_id) {
            Some(&mut floating_widget.widget)
        } else if let Some((main_widget_id, main_widget)) = &mut self.main_widget
            && *main_widget_id == widget_id
        {
            Some(main_widget)
        } else {
            None
        }
    }

    pub fn get_widget_entry<'a>(&'a self, widget_id: WidgetId) -> Option<&'a WidgetEntry> {
        if let Some(docked_widget) = self.docked_widgets.get(&widget_id) {
            Some(&docked_widget.widget)
        } else if let Some(floating_widget) = self.floating_widgets.get(&widget_id) {
            Some(&floating_widget.widget)
        } else if let Some((main_widget_id, main_widget)) = &self.main_widget
            && *main_widget_id == widget_id
        {
            Some(main_widget)
        } else {
            None
        }
    }

    pub fn get_focus_entry_mut<'a>(&'a mut self, widget_id: WidgetId) -> Option<FocusEntryMut<'a>> {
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

        if let Some((main_widget_id, main_widget)) = &mut self.main_widget
            && *main_widget_id == widget_id
        {
            if let Some(entry) = main_widget.as_focus_mut() {
                return Some(entry);
            }
        }

        None
    }

    pub fn get_focus_entry<'a>(&'a self, widget_id: WidgetId) -> Option<FocusEntryRef<'a>> {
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

        if let Some((main_widget_id, main_widget)) = &self.main_widget
            && *main_widget_id == widget_id
        {
            if let Some(entry) = main_widget.as_focus() {
                return Some(entry);
            }
        }

        None
    }

    pub fn main_widget_id(&self) -> Option<WidgetId> {
        self.main_widget.as_ref().map(|(id, _)| *id)
    }

    pub fn widget_type(&self, widget_id: WidgetId) -> Option<std::any::TypeId> {
        self.get_widget_entry(widget_id).map(WidgetEntry::widget_type_id)
    }

    pub fn focused_widget(&self) -> Result<ActiveWidget, WindowError> {
        let widget_id = self.focus_stack.last().copied().context(NoFocusedWidgetSnafu)?;
        self.active_widget(widget_id)
    }

    pub fn focus_stack_most_recent(&self) -> Result<ActiveWidget, WindowError> {
        for id in self.focus_stack.iter().rev() {
            if let Ok(info) = self.active_widget(*id) {
                return Ok(info);
            }
        }
        FocusStackEmptySnafu.fail()
    }

    pub fn active_widget(&self, widget_id: WidgetId) -> Result<ActiveWidget, WindowError> {
        let entry = self.get_focus_entry(widget_id).context(MissingWidgetSnafu { widget_id })?;

        Ok(ActiveWidget {
            id: widget_id,
            widget_type: entry.widget_type(),
            mode: entry.modes().current(),
        })
    }

    pub fn set_active_buffer(
        &mut self,
        buffer: Arc<RwLock<crate::buffer::Buffer>>,
        dispatch: &DispatchBus,
        settings: &GlobalSettings,
    ) -> Result<(), WindowError> {
        let buffer_id = buffer.read().id;
        self.active_buffer_id = Some(buffer_id);

        let widget_id = rand::random();
        let movement = settings.editor_movement.create();
        let editor_mode = settings.editor_movement.default_mode();
        let entry = FocusEntry::new(Box::new(Editor::new(buffer, movement)), editor_mode);
        self.main_widget = Some((widget_id, WidgetEntry::Focus(entry)));
        self.set_focus_existing(widget_id)?;

        dispatch.dispatch_event::<ChangedActiveBuffer>(buffer_id);
        Ok(())
    }

    pub fn set_main_widget(&mut self, widget_id: WidgetId, widget: WidgetEntry) {
        self.active_buffer_id = None;
        self.main_widget = Some((widget_id, widget));
    }

    pub fn set_focus<M: crate::mode::Mode>(
        &mut self,
        handle: FocusHandle<M::Widget>,
    ) -> Result<(), WindowError> {
        let widget_id = handle.id();
        if self.focus_stack.last().copied() == Some(widget_id) {
            return Ok(());
        }

        let expected_type = handle.widget_type_id();
        let Some(mut entry) = self.get_focus_entry_mut(widget_id) else {
            return MissingFocusWidgetSnafu { widget_id }.fail();
        };
        ensure!(
            entry.widget_type() == expected_type,
            WrongWidgetTypeSnafu {
                widget_id,
                mode: M::ID,
                expected: expected_type,
                actual: entry.widget_type(),
            }
        );

        entry.modes_mut().set(ModeId::new(M::ID));
        self.set_focus_existing(widget_id)
    }

    fn set_focus_existing(&mut self, widget_id: WidgetId) -> Result<(), WindowError> {
        if self.focus_stack.last().copied() == Some(widget_id) {
            return Ok(());
        }

        if let Some(prev_id) = self.focus_stack.last().copied() {
            if let Some(mut prev_entry) = self.get_focus_entry_mut(prev_id) {
                tracing::debug!("focus: blurring {prev_id:?}");
                prev_entry.widget_mut().on_blur();
            }
        }

        let Some(mut entry) = self.get_focus_entry_mut(widget_id) else {
            return MissingFocusWidgetSnafu { widget_id }.fail();
        };
        tracing::debug!("focus: focusing {widget_id:?}");
        entry.widget_mut().on_focus();

        self.focus_stack.retain(|id| *id != widget_id);
        self.focus_stack.push(widget_id);
        Ok(())
    }

    fn restore_focus_from_stack(&mut self) {
        tracing::debug!("focus: restore stack before = {:?}", self.focus_stack);
        while let Some(candidate) = self.focus_stack.pop() {
            if self.get_focus_entry(candidate).is_some() {
                tracing::debug!("focus: restore focusing {candidate:?}");
                let _ = self.set_focus_existing(candidate);
                return;
            }
            tracing::debug!("focus: restore skipping stale {candidate:?}");
        }
        tracing::debug!("focus: restore found no focusable widgets");
    }

    pub fn push_mode<M: crate::mode::Mode>(
        &mut self,
        handle: FocusHandle<M::Widget>,
    ) -> Result<(), WindowError> {
        let widget_id = handle.id();
        let Some(mut entry) = self.get_focus_entry_mut(widget_id) else {
            return MissingWidgetForModeSnafu { widget_id, mode: M::ID }.fail();
        };
        let expected = std::any::TypeId::of::<M::Widget>();
        ensure!(
            entry.widget_type() == expected,
            WrongWidgetTypeSnafu { widget_id, mode: M::ID, expected, actual: entry.widget_type() }
        );
        entry.modes_mut().push(ModeId::new(M::ID));
        Ok(())
    }

    pub fn clear_focus(&mut self) {
        if let Some(prev_id) = self.focus_stack.pop() {
            if let Some(mut entry) = self.get_focus_entry_mut(prev_id) {
                entry.widget_mut().on_blur();
            }
        }
    }

    pub fn handle_input(&mut self, input: &TerminalInput, ctx: &mut InputContext) -> InputResult {
        match input {
            TerminalInput::Key(_) | TerminalInput::Paste(_) => {
                if let Some(focused_id) = self.focus_stack.last().copied() {
                    if let Some(mut entry) = self.get_focus_entry_mut(focused_id) {
                        return entry.widget_mut().handle_input(input, ctx);
                    }
                    tracing::debug!("handle_input: focused id {focused_id:?} missing focus entry");
                } else {
                    tracing::debug!("handle_input: no focused widget for key/paste input");
                }
                InputResult::NotHandled
            }
            TerminalInput::Mouse(mouse) => {
                let target = self.widget_at(mouse.column, mouse.row);
                match target {
                    Ok(Some(active)) => {
                        if matches!(mouse.kind, crossterm::event::MouseEventKind::Down(_)) {
                            let _ = self.set_focus_existing(active.id);
                        }
                        if let Some(mut entry) = self.get_focus_entry_mut(active.id) {
                            return entry.widget_mut().handle_input(input, ctx);
                        }
                        InputResult::NotHandled
                    }
                    Ok(None) => InputResult::NotHandled,
                    Err(err) => {
                        tracing::error!("Failed to resolve widget at pointer: {err:#}");
                        InputResult::NotHandled
                    }
                }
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

    pub fn widget_at(&self, x: u16, y: u16) -> Result<Option<ActiveWidget>, WindowError> {
        let Some(widget_id) = self.widget_under_point(x, y) else {
            return Ok(None);
        };
        if let Ok(active) = self.active_widget(widget_id) { Ok(Some(active)) } else { Ok(None) }
    }

    pub fn render(
        &mut self,
        buffer: &mut ratatui::buffer::Buffer,
        area: Rect,
        render_ctx: &mut RenderContext,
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
            let active = self.active_widget(id).ok();
            let Some(widget) = self.get_widget_entry_mut(id) else {
                tracing::error!("Skipping render for widget {id:?}: widget not found");
                continue;
            };
            match widget {
                WidgetEntry::Render(entry) => {
                    let info = WidgetRenderInfo { id, widget_type: entry.widget_type };
                    render_ctx.set_current_widget(CurrentWidget::Render(info));
                    entry.widget.render(rect, buffer, render_ctx);
                }
                WidgetEntry::Focus(entry) => {
                    let Some(active) = active else {
                        tracing::error!("Skipping render for widget {id:?}: missing focus info");
                        continue;
                    };
                    render_ctx.set_current_widget(CurrentWidget::Focus(active));
                    entry.widget.render(rect, buffer, render_ctx);
                }
                WidgetEntry::FloatingRender(_) | WidgetEntry::FloatingFocus(_) => {
                    tracing::error!("Skipping render for widget {id:?}: floating widget in docked");
                }
            }
            self.widget_rects.insert(id, rect);
        }

        if let Some(main_id) = self.main_widget.as_ref().map(|(id, _)| *id) {
            let main_active = self.active_widget(main_id).ok();
            if let Some((id, main_widget)) = &mut self.main_widget {
                match main_widget {
                    WidgetEntry::Render(entry) => {
                        let info = WidgetRenderInfo { id: *id, widget_type: entry.widget_type };
                        render_ctx.set_current_widget(CurrentWidget::Render(info));
                        entry.widget.render(remaining_area, buffer, render_ctx);
                    }
                    WidgetEntry::Focus(entry) => {
                        let Some(active) = main_active else {
                            tracing::error!(
                                "Skipping render for main widget {main_id:?}: missing focus info"
                            );
                            return None;
                        };
                        render_ctx.set_current_widget(CurrentWidget::Focus(active));
                        entry.widget.render(remaining_area, buffer, render_ctx);
                    }
                    WidgetEntry::FloatingRender(_) | WidgetEntry::FloatingFocus(_) => {
                        tracing::error!(
                            "Skipping render for main widget {main_id:?}: floating slot"
                        );
                        return None;
                    }
                }
                self.widget_rects.insert(*id, remaining_area);
            }
        } else {
            Paragraph::new("TEST").centered().render(remaining_area, buffer);
        }

        let mut floating_ids: Vec<(WidgetId, u8)> =
            self.floating_widgets.iter().map(|(id, fw)| (*id, fw.z_index)).collect();
        floating_ids.sort_by_key(|(_, z_index)| *z_index);

        for (id, _) in floating_ids {
            let active = self.active_widget(id).ok();
            let Some(fw) = self.floating_widgets.get_mut(&id) else {
                tracing::error!("Skipping render for floating widget {id:?}: widget not found");
                continue;
            };
            let rect = match fw.widget.floating_area(area) {
                Some(rect) => rect,
                None => {
                    tracing::error!("Skipping render for floating widget {id:?}: missing layout");
                    continue;
                }
            };
            Clear.render(rect, buffer);
            match &mut fw.widget {
                WidgetEntry::FloatingRender(entry) => {
                    let info = WidgetRenderInfo { id, widget_type: entry.widget_type };
                    render_ctx.set_current_widget(CurrentWidget::Render(info));
                    entry.widget.render(rect, buffer, render_ctx);
                }
                WidgetEntry::FloatingFocus(entry) => {
                    let Some(active) = active else {
                        tracing::error!(
                            "Skipping render for floating widget {id:?}: missing focus info"
                        );
                        continue;
                    };
                    render_ctx.set_current_widget(CurrentWidget::Focus(active));
                    entry.widget.render(rect, buffer, render_ctx);
                }
                WidgetEntry::Render(_) | WidgetEntry::Focus(_) => {
                    tracing::error!(
                        "Skipping render for floating widget {id:?}: non-floating widget"
                    );
                    continue;
                }
            }
            self.widget_rects.insert(id, rect);
        }
        self.compute_cursor(render_ctx)
    }

    pub fn compute_cursor(&self, ctx: &RenderContext) -> Option<CursorRenderInfo> {
        let focused_id = self.focus_stack.last()?;
        let rect = self.widget_rects.get(focused_id)?;

        let cursor = self
            .get_focus_entry(*focused_id)
            .and_then(|entry| entry.widget().cursor(*rect, ctx))?;
        Some(CursorRenderInfo {
            primary: PrimaryCursor {
                position: (cursor.primary.x, cursor.primary.y),
                style: cursor.style,
                blink: cursor.blink,
            },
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
