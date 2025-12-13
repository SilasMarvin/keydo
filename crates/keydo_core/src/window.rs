use std::sync::Arc;

use ahash::RandomState;
use indexmap::IndexMap;
use parking_lot::RwLock;
use ratatui::layout::Constraint;
use ratatui::layout::Direction;
use ratatui::layout::Layout;
use ratatui::layout::Position;
use ratatui::layout::Rect;
use ratatui::widgets::Paragraph;
use ratatui::widgets::Widget;

use crate::buffer::ChangedActiveBuffer;
use crate::event::ActionContext;
use crate::event::KeydoEvent;
use crate::settings::GlobalSettings;
use crate::term::InputResult;
use crate::term::TerminalInput;
use crate::tui::widget::DockPosition;
use crate::tui::widget::DockedWidget;
use crate::tui::widget::FloatingWidget;
use crate::tui::widget::KeydoWidget;
use crate::tui::widget::WidgetId;
use crate::tui::widget::WidgetRenderContext;
use crate::tui::widget::cursor::Cursor;
use crate::tui::widget::cursor::CursorStyle;
use crate::tui::widget::editor::Editor;

pub type WindowId = u64;

pub struct WindowOpened;
impl KeydoEvent for WindowOpened {
    type Payload = WindowId;
}

pub struct Window {
    pub id: WindowId,
    pub width: u16,
    pub height: u16,
    pub docked_widgets: IndexMap<WidgetId, DockedWidget, RandomState>,
    pub floating_widgets: IndexMap<WidgetId, FloatingWidget, RandomState>,
    pub main_widget: Option<(WidgetId, Box<dyn KeydoWidget>)>,
    pub focus_stack: Vec<WidgetId>,
    pub widget_rects: IndexMap<WidgetId, Rect, RandomState>,
}

impl Window {
    pub fn new(width: u16, height: u16) -> Self {
        Self {
            id: rand::random(),
            width,
            height,
            docked_widgets: IndexMap::default(),
            floating_widgets: IndexMap::default(),
            main_widget: None,
            focus_stack: Vec::new(),
            widget_rects: IndexMap::default(),
        }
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
        widget_id
    }

    pub fn remove_widget(&mut self, widget_id: WidgetId) -> bool {
        self.docked_widgets.shift_remove(&widget_id).is_some()
            || self.floating_widgets.shift_remove(&widget_id).is_some()
            || self.main_widget.as_ref().is_some_and(|(id, _)| id == &widget_id) && {
                self.main_widget = None;
                true
            }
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

    pub fn set_active_buffer(
        &mut self,
        buffer: Arc<RwLock<crate::buffer::Buffer>>,
        ctx: &mut ActionContext,
        settings: &GlobalSettings,
    ) {
        let buffer_id = buffer.read().id;
        let widget_id = rand::random();
        let movement = settings.editor_movement.create();
        self.main_widget = Some((widget_id, Box::new(Editor::new(buffer, movement))));
        self.set_focus(widget_id);

        // TODO: This event should probably take the WidgetId as well
        //
        // Other thoughts:
        // Do we want it to be ChangedActiveBuffer?? Should it be ChnagedMainWidget? Or something?
        ctx.fire::<ChangedActiveBuffer>(buffer_id);
    }

    pub fn set_main_widget(&mut self, widget_id: WidgetId, widget: Box<dyn KeydoWidget>) {
        self.main_widget = Some((widget_id, widget));
        self.set_focus(widget_id);
    }

    pub fn set_focus(&mut self, widget_id: WidgetId) {
        if self.focus_stack.last().copied() == Some(widget_id) {
            return;
        }

        if let Some(prev_id) = self.focus_stack.last().copied() {
            if let Some(widget) = self.get_keydo_widget_mut(prev_id) {
                widget.on_blur();
            }
        }

        let focusable = if let Some(widget) = self.get_keydo_widget_mut(widget_id) {
            widget.is_focusable()
        } else {
            false
        };
        if !focusable {
            return;
        }

        if let Some(widget) = self.get_keydo_widget_mut(widget_id) {
            widget.on_focus();
        }

        self.focus_stack.retain(|id| *id != widget_id);
        self.focus_stack.push(widget_id);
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
        ctx: &mut crate::tui::widget::WidgetEventContext,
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
                let target = self.widget_under_point(mouse.column, mouse.row);
                if let Some(target_id) = target {
                    if matches!(mouse.kind, crossterm::event::MouseEventKind::Down(_)) {
                        self.set_focus(target_id);
                    }
                    if let Some(widget) = self.get_keydo_widget_mut(target_id) {
                        return widget.handle_input(input, ctx);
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

    pub fn render(
        &mut self,
        buffer: &mut ratatui::buffer::Buffer,
        area: Rect,
        mut ctx: WidgetRenderContext,
    ) {
        tracing::error!("RENDERING THE WINDOW");

        let mut remaining_area = area;
        self.widget_rects.clear();

        // We temporarily store pairs of (Widget, Rect) to render later
        let mut render_queue: Vec<(&Box<dyn KeydoWidget>, Rect, WidgetId)> = vec![];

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
                    (chunks[1], chunks[0]) // Note: chunks[1] is the bottom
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
            render_queue.push((&item.widget, target_area, *id));
        }

        // Render Docked Widgets (Status bars, etc.)
        for (widget, rect, id) in render_queue {
            widget.render(rect, buffer, &mut ctx);
            self.widget_rects.insert(id, rect);
        }

        // Render Main Buffer (takes whatever is left)
        if let Some((id, main_widget)) = &self.main_widget {
            main_widget.render(remaining_area, buffer, &mut ctx);
            self.widget_rects.insert(*id, remaining_area);
        } else {
            Paragraph::new("TEST").centered().render(remaining_area, buffer);
        }

        // Render Floating Widgets (Z-Index logic)
        for (id, fw) in self.floating_widgets.iter() {
            // Floating widgets decide their own rect based on the full screen
            let rect = (fw.area_calc)(area);
            fw.widget.render(rect, buffer, &mut ctx);
            self.widget_rects.insert(*id, rect);
        }

        if let Some(cursor) = self.compute_cursor() {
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

    fn compute_cursor(&self) -> Option<Cursor> {
        let focused_id = self.focus_stack.last()?;
        let rect = self.widget_rects.get(focused_id)?;

        self.get_keydo_widget(*focused_id).and_then(|w| w.cursor(*rect))
    }
}
