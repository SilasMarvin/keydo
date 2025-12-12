use std::any::Any;
use std::any::TypeId;
use std::marker::PhantomData;
use std::sync::Arc;

use ahash::AHashMap;
use ahash::RandomState;
use anyhow::bail;
use indexmap::IndexMap;
use parking_lot::RwLock;
use ratatui::layout::Constraint;
use ratatui::layout::Direction;
use ratatui::layout::Layout;
use ratatui::layout::Rect;
use ratatui::widgets::Paragraph;
use ratatui::widgets::Widget;

use crate::buffer::BufferMap;
use crate::buffer::ChangedActiveBuffer;
use crate::context::ActionContext;
use crate::context::Event;
use crate::event::KeydoEvent;
use crate::plugin::PluginResult;
use crate::tui::editor::Editor;
use crate::tui::widget::DockPosition;
use crate::tui::widget::DockedWidget;
use crate::tui::widget::FloatingWidget;
use crate::tui::widget::KeydoWidget;
use crate::tui::widget::WidgetContext;
use crate::tui::widget::WidgetId;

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
    pub event_listeners: AHashMap<TypeId, Vec<(WidgetId, Box<dyn RunnableEventListener>)>>,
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
            event_listeners: AHashMap::default(),
        }
    }

    pub fn add_docked_widget<T: KeydoWidget>(
        &mut self,
        widget: T,
        position: DockPosition,
        size: u16,
        priority: u8,
    ) -> WidgetId {
        let id = rand::random();
        self.docked_widgets
            .insert(id, DockedWidget::new(Box::new(widget), position, size, priority));
        self.docked_widgets.sort_by_key(|_, v| v.priority);
        id
    }

    // pub fn handle_term_event(&mut self, event: &crossterm::event::Event, ctx: &mut ActionContext)
    // {     // TODO: Dispatch to the active widget.
    //     // For now, just log it.
    //     tracing::info!("Window received terminal event: {:?}", event);
    // }

    pub fn process_event(&mut self, event: &Event, buffers: &mut BufferMap) -> PluginResult {
        let mut widget_context = WidgetContext::new(buffers);
        if let Some(window_listeners) = self.event_listeners.get(&event.event_type) {
            for (widget_id, listener) in window_listeners {
                // The rust borrow checker forbids us from using our helper functions that take
                // &mut self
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
                        event.event_type,
                        &*event.payload,
                        &mut widget_context,
                    )?;
                }
            }
        }

        Ok(())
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
        // The rust borrow checker forbids us from using our helper functions that take &mut self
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

    /// Selects an event type to listen for.
    ///
    /// # Example
    /// ```ignore
    /// window.on::<OpenedBuffer>().target::<StatusBar>(widget_id).call(Self::on_buffer_opened);
    /// ```
    pub fn on<'a, E: KeydoEvent>(&'a mut self) -> EventBinder<'a, E> {
        EventBinder { window: self, _marker: PhantomData }
    }

    pub fn render(
        &mut self,
        buffer: &mut ratatui::buffer::Buffer,
        area: Rect,
        buffers: &mut BufferMap,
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

        let mut context = WidgetContext { buffers };

        // Render Docked Widgets (Status bars, etc.)
        for (widget, rect) in render_queue {
            widget.render(rect, buffer, &mut context);
        }

        // Render Main Buffer (takes whatever is left)
        if let Some((_, main_widget)) = &self.main_widget {
            main_widget.render(remaining_area, buffer, &mut context);
        } else {
            Paragraph::new("TEST").centered().render(remaining_area, buffer);
        }

        // Render Floating Widgets (Z-Index logic)
        for fw in self.floating_widgets.values() {
            // Floating widgets decide their own rect based on the full screen
            let rect = (fw.area_calc)(area);
            fw.widget.render(rect, buffer, &mut context);
        }
    }
}

pub struct EventHandlerWithContext;
pub struct EventHandlerWithoutContext;

pub trait EventHandler<E: KeydoEvent, W: KeydoWidget, M>: Send + Sync + 'static {
    fn call(&self, plugin: &mut W, payload: &E::Payload, ctx: &mut WidgetContext) -> PluginResult;
}

// Impl for: fn(&mut W, &Payload)
impl<E: KeydoEvent, W: KeydoWidget, F> EventHandler<E, W, EventHandlerWithoutContext> for F
where
    F: Fn(&mut W, &E::Payload) -> PluginResult + Send + Sync + 'static,
{
    fn call(&self, plugin: &mut W, payload: &E::Payload, _ctx: &mut WidgetContext) -> PluginResult {
        (self)(plugin, payload)
    }
}

// Impl for: fn(&mut W, &Payload, &mut WidgetContext)
impl<E: KeydoEvent, W: KeydoWidget, F> EventHandler<E, W, EventHandlerWithContext> for F
where
    F: Fn(&mut W, &E::Payload, &mut WidgetContext) -> PluginResult + Send + Sync + 'static,
{
    fn call(&self, plugin: &mut W, payload: &E::Payload, ctx: &mut WidgetContext) -> PluginResult {
        (self)(plugin, payload, ctx)
    }
}

pub trait RunnableEventListener: Send + Sync + 'static {
    fn handle_event(
        &self,
        widget: &mut dyn Any,
        event_type: TypeId,
        payload: &(dyn Any + Send + Sync),
        ctx: &mut WidgetContext,
    ) -> PluginResult;
}

struct EventListenerWrapper<E: KeydoEvent, W: KeydoWidget, M> {
    _widget_type: PhantomData<W>,
    _event_type: PhantomData<E>,
    listener: Box<dyn EventHandler<E, W, M>>,
}

impl<E: KeydoEvent, W: KeydoWidget, M: Send + Sync + 'static> RunnableEventListener
    for EventListenerWrapper<E, W, M>
{
    fn handle_event(
        &self,
        widget: &mut dyn Any,
        event_type: TypeId,
        payload: &(dyn Any + Send + Sync),
        ctx: &mut WidgetContext,
    ) -> PluginResult {
        let Some(widget) = widget.downcast_mut::<W>() else {
            bail!("Type mismatch for widget downcast")
        };

        if let Some(payload) = payload.downcast_ref::<E::Payload>() {
            self.listener.call(widget, payload, ctx)
        } else {
            bail!("Payload type mismatch for event {:?}", event_type);
        }
    }
}

/// Helper struct used to chain event registration.
/// Created via `window.on::<Event>()`.
pub struct EventBinder<'a, E: KeydoEvent> {
    window: &'a mut Window,
    _marker: PhantomData<E>,
}

impl<'a, E: KeydoEvent> EventBinder<'a, E> {
    pub fn target<T: KeydoWidget>(self, widget_id: WidgetId) -> EventBinderWithTarget<'a, E, T> {
        // TODO: Confirm that widget_id exists and if possible the types match up?
        //
        // Might want to take in some kind of WidgetHandle instead that has type information
        EventBinderWithTarget {
            window: self.window,
            _target: PhantomData,
            widget_id,
            _marker: PhantomData,
        }
    }
}

/// Helper struct used to chain event registration.
/// Created via `window.on::<Event>()`.
pub struct EventBinderWithTarget<'a, E: KeydoEvent, W: KeydoWidget> {
    window: &'a mut Window,
    _target: PhantomData<W>,
    widget_id: WidgetId,
    _marker: PhantomData<E>,
}

impl<'a, E: KeydoEvent, W: KeydoWidget> EventBinderWithTarget<'a, E, W> {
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

        self.window
            .event_listeners
            .entry(event_type)
            .or_default()
            .push((self.widget_id, Box::new(wrapper)));
    }
}
