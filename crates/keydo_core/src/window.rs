use std::sync::Arc;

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
use crate::tui::editor::Editor;
use crate::tui::widget::DockPosition;
use crate::tui::widget::DockedWidget;
use crate::tui::widget::FloatingWidget;
use crate::tui::widget::KeydoWidget;
use crate::tui::widget::WidgetContext;

pub type WindowId = u64;

pub struct WindowOpened;
impl KeydoEvent for WindowOpened {
    type Payload = WindowId;
}

pub struct Window {
    pub id: WindowId,
    pub width: u16,
    pub height: u16,
    pub docked_widgets: Vec<DockedWidget>,
    pub floating_widgets: Vec<FloatingWidget>,
    pub main_widget: Option<Box<dyn KeydoWidget + Send + Sync + 'static>>,
}

impl Window {
    pub fn new(width: u16, height: u16) -> Self {
        Self {
            id: rand::random(),
            width,
            height,
            docked_widgets: vec![],
            floating_widgets: vec![],
            main_widget: None,
        }
    }

    pub fn add_docked_widget(&mut self, widget: DockedWidget) {
        self.docked_widgets.push(widget);
    }

    // pub fn handle_term_event(&mut self, event: &crossterm::event::Event, ctx: &mut ActionContext)
    // {     // TODO: Dispatch to the active widget.
    //     // For now, just log it.
    //     tracing::info!("Window received terminal event: {:?}", event);
    // }

    pub fn set_active_buffer(
        &mut self,
        buffer: Arc<RwLock<crate::buffer::Buffer>>,
        ctx: &mut ActionContext,
    ) {
        let buffer_id = buffer.read().id;
        self.main_widget = Some(Box::new(Editor::new(buffer)));

        ctx.fire::<ChangedActiveBuffer>(buffer_id);
    }

    pub fn render(&mut self, buffer: &mut ratatui::buffer::Buffer, area: Rect) {
        tracing::error!("RENDERING THE WINDOW");

        let mut remaining_area = area;

        // 1. Sort docked widgets by priority so outer ones render first
        self.docked_widgets.sort_by_key(|w| w.priority);

        // 2. Layout Calculation Loop (The "Slicing")
        // We temporarily store pairs of (Widget, Rect) to render later
        let mut render_queue: Vec<(&Box<dyn KeydoWidget + Send + Sync + 'static>, Rect)> = vec![];

        for item in &self.docked_widgets {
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

        // 3. Render everything in order with context
        let context = WidgetContext {};

        // Render Docked Widgets (Status bars, etc.)
        for (widget, rect) in render_queue {
            widget.render(rect, buffer, &context);
        }

        // Render Main Buffer (takes whatever is left)
        if let Some(main_widget) = &self.main_widget {
            main_widget.render(remaining_area, buffer, &context);
        } else {
            Paragraph::new("TEST").centered().render(remaining_area, buffer);
        }

        // Render Floating Widgets (Z-Index logic)
        self.floating_widgets.sort_by_key(|w| w.z_index);
        for fw in &self.floating_widgets {
            // Floating widgets decide their own rect based on the full screen
            let rect = (fw.area_calc)(area);
            fw.widget.render(rect, buffer, &context);
        }
    }
}
