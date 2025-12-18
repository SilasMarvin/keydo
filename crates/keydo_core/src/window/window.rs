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

use crate::buffer::BufferId;
use crate::buffer::BufferMap;
use crate::buffer::ChangedActiveBuffer;
use crate::event::Event;
use crate::event::EventQueue;
use crate::event::KeydoEvent;
use crate::mode::ModeId;
use crate::mode::ModeStacks;
use crate::plugin::PluginResult;
use crate::settings::GlobalSettings;
use crate::term::InputResult;
use crate::term::TerminalEvent;
use crate::term::TerminalInput;
use crate::tui::widget::DockPosition;
use crate::tui::widget::DockedWidget;
use crate::tui::widget::FloatingWidget;
use crate::tui::widget::KeydoWidget;
use crate::tui::widget::WidgetId;
use crate::tui::widget::WidgetInputContext;
use crate::tui::widget::WidgetRenderContext;
use crate::tui::widget::cursor::Cursor;
use crate::tui::widget::cursor::CursorStyle;
use crate::tui::widget::editor::Editor;
use crate::window::WindowCommand;
use crate::window::WindowSnapshot;
use crate::window::listener::RunnableEventListener;

pub type WindowId = u64;

pub struct WindowOpened;
impl KeydoEvent for WindowOpened {
    type Payload = WindowId;
}

#[derive(Debug, PartialEq, Eq, Hash)]
pub struct WidgetHandle<T: KeydoWidget> {
    id: WidgetId,
    _marker: PhantomData<T>,
}

// See: https://users.rust-lang.org/t/how-to-copy-phantomdata-of-un-clone-able-types/82229
impl<T: KeydoWidget> Clone for WidgetHandle<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T: KeydoWidget> Copy for WidgetHandle<T> {}

impl<T: KeydoWidget> WidgetHandle<T> {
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
pub struct ActiveHandle<T: KeydoWidget> {
    pub handle: WidgetHandle<T>,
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
    pub main_widget: Option<(WidgetId, Box<dyn KeydoWidget>)>,
    pub focus_stack: Vec<WidgetId>,
    pub widget_rects: IndexMap<WidgetId, Rect, RandomState>,
    pub modes: ModeStacks,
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
            modes: ModeStacks::new(),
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
        events: &mut EventQueue,
        action_queue: &mut crate::action::ActionQueue,
        actions: &crate::action::ActionRegistry,
    ) -> PluginResult {
        let snapshot = WindowSnapshot::new(self);
        let mut commands = Vec::new();
        let mut ctx = WidgetInputContext::new(
            buffers,
            snapshot,
            &mut commands,
            settings,
            events,
            action_queue,
            actions,
        );

        if event.event_type == TypeId::of::<TerminalEvent>() {
            if let Some(term_event) = event.payload.downcast_ref::<crossterm::event::Event>() {
                if let Some(input) = map_terminal_input(term_event) {
                    let _ = self.handle_input(&input, &mut ctx);
                }
            }
        }

        if let Some(window_listeners) = self.listeners.get(&event.event_type) {
            for (widget_id, expected_type, listener) in window_listeners {
                // The rust borrow checker forces use to duplicate code here as it wont' allow us
                // to use self.get_keydo_widget_mut
                let widget = if let Some(docked_widget) = self.docked_widgets.get_mut(widget_id) {
                    Some(&mut docked_widget.widget)
                } else if let Some(floating_widget) = self.floating_widgets.get_mut(widget_id) {
                    Some(&mut floating_widget.widget)
                } else if let Some((main_widget_id, main_widget)) = &mut self.main_widget
                    && main_widget_id == widget_id
                {
                    Some(main_widget)
                } else {
                    None
                };

                if let Some(widget) = widget {
                    listener.handle_event(
                        &mut **widget,
                        *expected_type,
                        event.event_type,
                        &*event.payload,
                        &mut ctx,
                    )?;
                }
            }
        }

        self.apply_commands(&mut commands, buffers, settings, events)
    }

    pub fn apply_commands(
        &mut self,
        commands: &mut Vec<WindowCommand>,
        buffers: &mut BufferMap,
        settings: &GlobalSettings,
        events: &mut EventQueue,
    ) -> PluginResult {
        for command in commands.drain(..) {
            match command {
                WindowCommand::AddDocked { widget_id, widget, position, size, priority } => {
                    self.add_docked_widget_with_id(widget_id, widget, position, size, priority);
                }
                WindowCommand::AddFloating { widget_id, widget, z_index, area_calc } => {
                    self.add_floating_widget_with_id(widget_id, widget, z_index, area_calc);
                }
                WindowCommand::SetMain { widget_id, widget } => {
                    self.set_main_widget(widget_id, widget);
                }
                WindowCommand::RemoveWidget { widget_id } => {
                    self.remove_widget(widget_id);
                }
                WindowCommand::SetFocus { widget_id, mode } => {
                    let _ = self.set_focus_with_mode_id(widget_id, mode);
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
                        if let Err(err) = self.set_active_buffer(buffer, events, settings) {
                            tracing::error!("Failed to set active buffer: {err:#}");
                        }
                    }
                }
            }
        }

        Ok(())
    }

    pub fn add_docked_widget_with_id(
        &mut self,
        widget_id: WidgetId,
        widget: Box<dyn KeydoWidget>,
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
        widget: Box<dyn KeydoWidget>,
        z_index: u8,
        area_calc: Box<dyn Fn(Rect) -> Rect + Send + Sync + 'static>,
    ) -> WidgetId {
        self.floating_widgets.insert(widget_id, FloatingWidget { widget, z_index, area_calc });
        self.floating_widgets.sort_by_key(|_, v| v.z_index);
        widget_id
    }

    pub fn remove_widget(&mut self, widget_id: WidgetId) -> bool {
        let removed = self.docked_widgets.shift_remove(&widget_id).is_some()
            || self.floating_widgets.shift_remove(&widget_id).is_some()
            || self.main_widget.as_ref().is_some_and(|(id, _)| id == &widget_id) && {
                self.main_widget = None;
                self.active_buffer_id = None;
                true
            };
        if removed {
            self.modes.remove_widget(widget_id);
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

    pub fn get_keydo_widget_mut<'a>(
        &'a mut self,
        widget_id: WidgetId,
    ) -> Option<&'a mut Box<dyn KeydoWidget>> {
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

    pub fn get_keydo_widget<'a>(&'a self, widget_id: WidgetId) -> Option<&'a Box<dyn KeydoWidget>> {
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

    // TODO: We should really put some thought into these interfaces.
    // I kind of think focused_widget should return a Widget with a Mode guaranteed
    // If there is no focused widget then we should close. Basically, there are invariatns we know
    // to be true, we should enforce them and shield the end user of our API from dealing with them

    pub fn main_widget_id(&self) -> Option<WidgetId> {
        self.main_widget.as_ref().map(|(id, _)| *id)
    }

    pub fn widget_type(&self, widget_id: WidgetId) -> Option<std::any::TypeId> {
        self.get_keydo_widget(widget_id).map(|w| w.as_ref().type_id())
    }

    pub fn focused_widget(&self) -> anyhow::Result<ActiveWidget> {
        let widget_id =
            *self.focus_stack.last().ok_or_else(|| anyhow::anyhow!("No focused widget"))?;
        self.active_widget(widget_id)
    }

    pub fn focus_stack_most_recent(&self) -> anyhow::Result<ActiveWidget> {
        for id in self.focus_stack.iter().rev() {
            if let Ok(info) = self.active_widget(*id) {
                return Ok(info);
            }
        }
        anyhow::bail!("Focus stack empty");
    }

    pub fn active_widget(&self, widget_id: WidgetId) -> anyhow::Result<ActiveWidget> {
        let widget_type = self
            .widget_type(widget_id)
            .ok_or_else(|| anyhow::anyhow!("Widget {widget_id:?} not found"))?;
        let mode = self
            .modes
            .current_for_widget(widget_id)
            .map(|m| m.id)
            .ok_or_else(|| anyhow::anyhow!("Widget {widget_id:?} has no active mode"))?;
        Ok(ActiveWidget { id: widget_id, widget_type, mode })
    }

    pub fn set_active_buffer(
        &mut self,
        buffer: Arc<RwLock<crate::buffer::Buffer>>,
        ctx: &mut EventQueue,
        settings: &GlobalSettings,
    ) -> anyhow::Result<()> {
        let buffer_id = buffer.read().id;
        self.active_buffer_id = Some(buffer_id);

        let widget_id = rand::random();
        let movement = settings.editor_movement.create();
        self.main_widget = Some((widget_id, Box::new(Editor::new(buffer, movement))));
        let editor_mode = settings.editor_movement.default_mode();
        self.set_focus_with_mode_id(widget_id, editor_mode)?;

        ctx.fire::<ChangedActiveBuffer>(buffer_id);
        Ok(())
    }

    pub fn set_main_widget(&mut self, widget_id: WidgetId, widget: Box<dyn KeydoWidget>) {
        self.active_buffer_id = None;
        self.main_widget = Some((widget_id, widget));
    }

    pub fn set_focus<M: crate::mode::Mode>(
        &mut self,
        handle: WidgetHandle<M::Widget>,
    ) -> anyhow::Result<()> {
        let widget_id = handle.id();
        if self.focus_stack.last().copied() == Some(widget_id) {
            return Ok(());
        }

        if let Some(prev_id) = self.focus_stack.last().copied() {
            if let Some(widget) = self.get_keydo_widget_mut(prev_id) {
                widget.on_blur();
            }
        }

        let Some(widget_type) = self.widget_type(widget_id) else {
            anyhow::bail!("Cannot focus missing widget {widget_id}");
        };
        if widget_type != handle.widget_type_id() {
            anyhow::bail!(
                "Focusing widget {widget_id} with wrong mode type {}; widget type was {:?}",
                M::ID,
                widget_type
            );
        }
        if let Some(widget) = self.get_keydo_widget_mut(widget_id) {
            if !widget.is_focusable() {
                return Ok(());
            }
        }

        self.modes.set_mode(widget_id, widget_type, ModeId::new(M::ID))?;

        if let Some(widget) = self.get_keydo_widget_mut(widget_id) {
            widget.on_focus();
        }

        self.focus_stack.retain(|id| *id != widget_id);
        self.focus_stack.push(widget_id);
        Ok(())
    }

    fn set_focus_with_mode_id(&mut self, widget_id: WidgetId, mode: ModeId) -> anyhow::Result<()> {
        if self.focus_stack.last().copied() == Some(widget_id) {
            return Ok(());
        }

        if let Some(prev_id) = self.focus_stack.last().copied() {
            if let Some(widget) = self.get_keydo_widget_mut(prev_id) {
                widget.on_blur();
            }
        }

        let Some(widget_type) = self.widget_type(widget_id) else {
            anyhow::bail!("Cannot focus missing widget {widget_id}");
        };
        if let Some(widget) = self.get_keydo_widget_mut(widget_id) {
            if !widget.is_focusable() {
                return Ok(());
            }
        }

        self.modes.set_mode(widget_id, widget_type, mode)?;

        if let Some(widget) = self.get_keydo_widget_mut(widget_id) {
            widget.on_focus();
        }

        self.focus_stack.retain(|id| *id != widget_id);
        self.focus_stack.push(widget_id);
        Ok(())
    }

    pub fn push_mode<M: crate::mode::Mode>(
        &mut self,
        handle: WidgetHandle<M::Widget>,
    ) -> anyhow::Result<()> {
        let widget_id = handle.id();
        let Some(widget_type) = self.widget_type(widget_id) else {
            anyhow::bail!("Widget {widget_id:?} not found for pushing mode {}", M::ID);
        };
        self.modes.push::<M>(widget_id, widget_type)
    }

    pub fn clear_focus(&mut self) {
        if let Some(prev_id) = self.focus_stack.pop() {
            if let Some(widget) = self.get_keydo_widget_mut(prev_id) {
                widget.on_blur();
            }
        }
    }

    pub fn handle_input(
        &mut self,
        input: &TerminalInput,
        ctx: &mut WidgetInputContext,
    ) -> InputResult {
        match input {
            TerminalInput::Key(_) | TerminalInput::Paste(_) => {
                if let Some(focused_id) = self.focus_stack.last().copied() {
                    if let Some(widget) = self.get_keydo_widget_mut(focused_id) {
                        if widget.is_focusable() {
                            return widget.handle_input(input, ctx);
                        }
                    }
                }
                InputResult::NotHandled
            }
            TerminalInput::Mouse(mouse) => {
                let target = self.widget_at(mouse.column, mouse.row);
                match target {
                    Ok(Some(active)) => {
                        if matches!(mouse.kind, crossterm::event::MouseEventKind::Down(_)) {
                            let _ = self.set_focus_with_mode_id(active.id, active.mode);
                        }
                        if let Some(widget) = self.get_keydo_widget_mut(active.id) {
                            return widget.handle_input(input, ctx);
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

    pub fn widget_at(&self, x: u16, y: u16) -> anyhow::Result<Option<ActiveWidget>> {
        let Some(widget_id) = self.widget_under_point(x, y) else {
            return Ok(None);
        };
        let active = self.active_widget(widget_id)?;
        Ok(Some(active))
    }

    pub fn render(
        &mut self,
        buffer: &mut ratatui::buffer::Buffer,
        area: Rect,
        mut ctx: WidgetRenderContext,
    ) {
        tracing::error!("RENDERING THE WINDOW");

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
            let Ok(active) = self.active_widget(id) else {
                tracing::error!("Skipping render for widget {id:?}: missing mode/type info");
                continue;
            };
            let Some(widget) = self.get_keydo_widget_mut(id) else {
                tracing::error!("Skipping render for widget {id:?}: widget not found");
                continue;
            };
            ctx.set_current_widget(active);
            widget.render(rect, buffer, &mut ctx);
            self.widget_rects.insert(id, rect);
        }

        if let Some(main_id) = self.main_widget.as_ref().map(|(id, _)| *id) {
            let Ok(active) = self.active_widget(main_id) else {
                tracing::error!(
                    "Skipping render for main widget {main_id:?}: missing mode/type info"
                );
                return;
            };
            if let Some((id, main_widget)) = &mut self.main_widget {
                ctx.set_current_widget(active);
                main_widget.render(remaining_area, buffer, &mut ctx);
                self.widget_rects.insert(*id, remaining_area);
            }
        } else {
            Paragraph::new("TEST").centered().render(remaining_area, buffer);
        }

        let mut floating_ids: Vec<(WidgetId, u8)> =
            self.floating_widgets.iter().map(|(id, fw)| (*id, fw.z_index)).collect();
        floating_ids.sort_by_key(|(_, z_index)| *z_index);

        for (id, _) in floating_ids {
            let Ok(active) = self.active_widget(id) else {
                tracing::error!(
                    "Skipping render for floating widget {id:?}: missing mode/type info"
                );
                continue;
            };
            let Some(fw) = self.floating_widgets.get_mut(&id) else {
                tracing::error!("Skipping render for floating widget {id:?}: widget not found");
                continue;
            };
            let rect = (fw.area_calc)(area);
            Clear.render(rect, buffer);
            ctx.set_current_widget(active);
            fw.widget.render(rect, buffer, &mut ctx);
            self.widget_rects.insert(id, rect);
        }

        // TODO: This is just wrong lol. I think we have to set the cursor using crossterm but I
        // don't think that will work very nicely with our server -> client system.
        if let Some(cursor) = self.compute_cursor(&ctx) {
            let symbol = match cursor.style {
                CursorStyle::Block => "█",
                CursorStyle::Underline => "▁",
                CursorStyle::Bar => "▏",
            };
            if let Some(cell) = buffer.cell_mut((cursor.primary.x, cursor.primary.y)) {
                cell.set_symbol(symbol);
            }
            for extra in cursor.extras {
                if let Some(cell) = buffer.cell_mut((extra.x, extra.y)) {
                    cell.set_symbol(symbol);
                }
            }
        }
    }

    fn compute_cursor(&self, ctx: &WidgetRenderContext) -> Option<Cursor> {
        let focused_id = self.focus_stack.last()?;
        let rect = self.widget_rects.get(focused_id)?;

        self.get_keydo_widget(*focused_id).and_then(|w| w.cursor(*rect, ctx))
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
