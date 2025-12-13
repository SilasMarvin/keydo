use std::sync::Arc;

use ahash::RandomState;
use indexmap::IndexMap;
use parking_lot::RwLock;
use ratatui::layout::Constraint;
use ratatui::layout::Direction;
use ratatui::layout::Layout;
use ratatui::layout::Rect;
use ratatui::widgets::Paragraph;
use ratatui::widgets::Widget;

use crate::buffer::ChangedActiveBuffer;
use crate::context::ActionContext;
use crate::event::KeydoEvent;
use crate::tui::widget::DockPosition;
use crate::tui::widget::DockedWidget;
use crate::tui::widget::FloatingWidget;
use crate::tui::widget::KeydoWidget;
use crate::tui::widget::WidgetId;
use crate::tui::widget::WidgetRenderContext;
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

    pub fn set_active_buffer(
        &mut self,
        buffer: Arc<RwLock<crate::buffer::Buffer>>,
        ctx: &mut ActionContext,
    ) {
        let buffer_id = buffer.read().id;
        let widget_id = rand::random();
        self.main_widget = Some((widget_id, Box::new(Editor::new(buffer))));

        // TODO: This event should probably take the WidgetId as well
        //
        // Other thoughts:
        // Do we want it to be ChangedActiveBuffer?? Should it be ChnagedMainWidget? Or something?
        ctx.fire::<ChangedActiveBuffer>(buffer_id);
    }

    pub fn set_main_widget(&mut self, widget_id: WidgetId, widget: Box<dyn KeydoWidget>) {
        self.main_widget = Some((widget_id, widget));
    }

    pub fn render(
        &mut self,
        buffer: &mut ratatui::buffer::Buffer,
        area: Rect,
        mut ctx: WidgetRenderContext,
    ) {
        tracing::error!("RENDERING THE WINDOW");

        let mut remaining_area = area;

        // We temporarily store pairs of (Widget, Rect) to render later
        let mut render_queue: Vec<(&Box<dyn KeydoWidget>, Rect)> = vec![];

        for item in self.docked_widgets.values() {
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
            render_queue.push((&item.widget, target_area));
        }

        // Render Docked Widgets (Status bars, etc.)
        for (widget, rect) in render_queue {
            widget.render(rect, buffer, &mut ctx);
        }

        // Render Main Buffer (takes whatever is left)
        if let Some((_, main_widget)) = &self.main_widget {
            main_widget.render(remaining_area, buffer, &mut ctx);
        } else {
            Paragraph::new("TEST").centered().render(remaining_area, buffer);
        }

        // Render Floating Widgets (Z-Index logic)
        for fw in self.floating_widgets.values() {
            // Floating widgets decide their own rect based on the full screen
            let rect = (fw.area_calc)(area);
            fw.widget.render(rect, buffer, &mut ctx);
        }
    }
}
