use std::any::Any;
use std::any::TypeId;
use std::marker::PhantomData;

use ahash::AHashMap;
use anyhow::bail;
use ratatui::layout::Rect;

use crate::buffer::BufferId;
use crate::buffer::BufferMap;
use crate::event::ActionContext;
use crate::event::Event;
use crate::event::KeydoEvent;
use crate::plugin::PluginResult;
use crate::settings::GlobalSettings;
use crate::term::TerminalEvent;
use crate::term::TerminalInput;
use crate::tui::widget::DockPosition;
use crate::tui::widget::KeydoWidget;
use crate::tui::widget::WidgetEventContext;
use crate::tui::widget::WidgetId;
use crate::window::Window;
use crate::window::WindowId;

pub enum UiCommand {
    AddDocked {
        widget_id: WidgetId,
        widget: Box<dyn KeydoWidget>,
        position: DockPosition,
        size: u16,
        priority: u8,
    },
    AddFloating {
        widget_id: WidgetId,
        widget: Box<dyn KeydoWidget>,
        z_index: u8,
        area_calc: Box<dyn Fn(Rect) -> Rect + Send + Sync + 'static>,
    },
    SetMain {
        widget_id: WidgetId,
        widget: Box<dyn KeydoWidget>,
    },
    RemoveWidget {
        widget_id: WidgetId,
    },
    SetFocus {
        widget_id: WidgetId,
    },
    ClearFocus,
    RegisterListener {
        event_type: TypeId,
        widget_id: WidgetId,
        listener: Box<dyn RunnableEventListener>,
    },
    UnregisterListener {
        event_type: TypeId,
        widget_id: WidgetId,
    },
    SetActiveBuffer {
        buffer_id: BufferId,
    },
}

pub struct UiCommander<'a> {
    window_id: WindowId,
    commands: &'a mut Vec<UiCommand>,
}

impl<'a> UiCommander<'a> {
    pub fn new(window_id: WindowId, commands: &'a mut Vec<UiCommand>) -> Self {
        Self { window_id, commands }
    }

    pub fn reborrow<'b>(&'b mut self) -> UiCommander<'b> {
        UiCommander { window_id: self.window_id, commands: self.commands }
    }

    pub fn window_id(&self) -> WindowId {
        self.window_id
    }

    pub fn add_docked_widget<T: KeydoWidget>(
        &mut self,
        widget: T,
        position: DockPosition,
        size: u16,
        priority: u8,
    ) -> WidgetId {
        let widget_id = rand::random();
        self.commands.push(UiCommand::AddDocked {
            widget_id,
            widget: Box::new(widget),
            position,
            size,
            priority,
        });
        widget_id
    }

    pub fn add_floating_widget<T: KeydoWidget>(
        &mut self,
        widget: T,
        z_index: u8,
        area_calc: Box<dyn Fn(Rect) -> Rect + Send + Sync + 'static>,
    ) -> WidgetId {
        let widget_id = rand::random();
        self.commands.push(UiCommand::AddFloating {
            widget_id,
            widget: Box::new(widget),
            z_index,
            area_calc,
        });
        widget_id
    }

    pub fn set_main_widget<T: KeydoWidget>(&mut self, widget: T) -> WidgetId {
        let widget_id = rand::random();
        self.commands.push(UiCommand::SetMain { widget_id, widget: Box::new(widget) });
        widget_id
    }

    pub fn remove_widget(&mut self, widget_id: WidgetId) {
        self.commands.push(UiCommand::RemoveWidget { widget_id });
    }

    pub fn set_active_buffer(&mut self, buffer_id: BufferId) {
        self.commands.push(UiCommand::SetActiveBuffer { buffer_id });
    }

    pub fn set_focus(&mut self, widget_id: WidgetId) {
        self.commands.push(UiCommand::SetFocus { widget_id });
    }

    pub fn clear_focus(&mut self) {
        self.commands.push(UiCommand::ClearFocus);
    }

    pub fn on<E: KeydoEvent>(&mut self) -> UiEventBinder<'_, 'a, E> {
        UiEventBinder { commander: self, _marker: PhantomData }
    }

    pub fn off<E: KeydoEvent>(&mut self, widget_id: WidgetId) {
        let event_type = TypeId::of::<E>();
        self.commands.push(UiCommand::UnregisterListener { event_type, widget_id });
    }
}

#[derive(Clone, Copy)]
pub struct UiRenderCommander {
    window_id: WindowId,
}

impl UiRenderCommander {
    pub fn new(window_id: WindowId) -> Self {
        Self { window_id }
    }

    pub fn window_id(&self) -> WindowId {
        self.window_id
    }
}

pub struct UiEventBinder<'cmd, 'a, E: KeydoEvent> {
    commander: &'cmd mut UiCommander<'a>,
    _marker: PhantomData<E>,
}

impl<'cmd, 'a, E: KeydoEvent> UiEventBinder<'cmd, 'a, E> {
    pub fn target<W: KeydoWidget>(
        self,
        widget_id: WidgetId,
    ) -> UiEventBinderWithTarget<'cmd, 'a, E, W> {
        UiEventBinderWithTarget { commander: self.commander, widget_id, _marker: PhantomData }
    }
}

pub struct UiEventBinderWithTarget<'cmd, 'a, E: KeydoEvent, W: KeydoWidget> {
    commander: &'cmd mut UiCommander<'a>,
    widget_id: WidgetId,
    _marker: PhantomData<(E, W)>,
}

impl<'cmd, 'a, E: KeydoEvent, W: KeydoWidget> UiEventBinderWithTarget<'cmd, 'a, E, W> {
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

        self.commander.commands.push(UiCommand::RegisterListener {
            event_type,
            widget_id: self.widget_id,
            listener: Box::new(wrapper),
        });
    }
}

pub struct UiRuntime {
    listeners: AHashMap<TypeId, Vec<(WidgetId, Box<dyn RunnableEventListener>)>>,
}

impl UiRuntime {
    pub fn new() -> Self {
        Self { listeners: AHashMap::default() }
    }

    pub fn commander<'a>(
        &self,
        window_id: WindowId,
        commands: &'a mut Vec<UiCommand>,
    ) -> UiCommander<'a> {
        UiCommander::new(window_id, commands)
    }

    pub fn listeners(&self) -> &AHashMap<TypeId, Vec<(WidgetId, Box<dyn RunnableEventListener>)>> {
        &self.listeners
    }

    pub fn dispatch_widget_event(
        listeners: &AHashMap<TypeId, Vec<(WidgetId, Box<dyn RunnableEventListener>)>>,
        event: &Event,
        window: &mut Window,
        buffers: &mut BufferMap,
        settings: &GlobalSettings,
        mut commander: UiCommander<'_>,
    ) -> PluginResult {
        let mut ctx = WidgetEventContext::new(buffers, commander.reborrow(), settings);

        if event.event_type == TypeId::of::<TerminalEvent>() {
            if let Some(term_event) = event.payload.downcast_ref::<crossterm::event::Event>() {
                if let Some(input) = map_terminal_input(term_event) {
                    let _ = window.handle_input(&input, &mut ctx);
                }
            }
        }

        if let Some(window_listeners) = listeners.get(&event.event_type) {
            for (widget_id, listener) in window_listeners {
                if let Some(widget) = window.get_keydo_widget_mut(*widget_id) {
                    listener.handle_event(
                        &mut **widget,
                        event.event_type,
                        &*event.payload,
                        &mut ctx,
                    )?;
                }
            }
        }

        Ok(())
    }

    pub fn apply_commands(
        &mut self,
        commands: &mut Vec<UiCommand>,
        window: &mut Window,
        buffers: &mut BufferMap,
        settings: &GlobalSettings,
        actions: &mut ActionContext,
    ) -> PluginResult {
        for command in commands.drain(..) {
            match command {
                UiCommand::AddDocked { widget_id, widget, position, size, priority } => {
                    window.add_docked_widget_with_id(widget_id, widget, position, size, priority);
                }
                UiCommand::AddFloating { widget_id, widget, z_index, area_calc } => {
                    window.add_floating_widget_with_id(widget_id, widget, z_index, area_calc);
                }
                UiCommand::SetMain { widget_id, widget } => {
                    window.set_main_widget(widget_id, widget);
                }
                UiCommand::RemoveWidget { widget_id } => {
                    window.remove_widget(widget_id);
                }
                UiCommand::SetFocus { widget_id } => {
                    window.set_focus(widget_id);
                }
                UiCommand::ClearFocus => {
                    window.clear_focus();
                }
                UiCommand::RegisterListener { event_type, widget_id, listener } => {
                    self.listeners.entry(event_type).or_default().push((widget_id, listener));
                }
                UiCommand::UnregisterListener { event_type, widget_id } => {
                    if let Some(listeners) = self.listeners.get_mut(&event_type) {
                        listeners.retain(|(id, _)| *id != widget_id);
                    }
                }
                UiCommand::SetActiveBuffer { buffer_id } => {
                    if let Some(buffer) = buffers.get(&buffer_id).cloned() {
                        window.set_active_buffer(buffer, actions, settings);
                    }
                }
            }
        }

        Ok(())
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

pub struct EventHandlerWithContext;
pub struct EventHandlerWithoutContext;

pub trait EventHandler<E: KeydoEvent, W: KeydoWidget, M>: Send + Sync + 'static {
    fn call(
        &self,
        plugin: &mut W,
        payload: &E::Payload,
        ctx: &mut WidgetEventContext,
    ) -> PluginResult;
}

// Impl for: fn(&mut W, &Payload)
impl<E: KeydoEvent, W: KeydoWidget, F> EventHandler<E, W, EventHandlerWithoutContext> for F
where
    F: Fn(&mut W, &E::Payload) -> PluginResult + Send + Sync + 'static,
{
    fn call(
        &self,
        plugin: &mut W,
        payload: &E::Payload,
        _ctx: &mut WidgetEventContext,
    ) -> PluginResult {
        (self)(plugin, payload)
    }
}

// Impl for: fn(&mut W, &Payload, &mut WidgetEventContext)
impl<E: KeydoEvent, W: KeydoWidget, F> EventHandler<E, W, EventHandlerWithContext> for F
where
    F: Fn(&mut W, &E::Payload, &mut WidgetEventContext) -> PluginResult + Send + Sync + 'static,
{
    fn call(
        &self,
        plugin: &mut W,
        payload: &E::Payload,
        ctx: &mut WidgetEventContext,
    ) -> PluginResult {
        (self)(plugin, payload, ctx)
    }
}

pub trait RunnableEventListener: Send + Sync + 'static {
    fn handle_event(
        &self,
        widget: &mut dyn Any,
        event_type: TypeId,
        payload: &(dyn Any + Send + Sync),
        ctx: &mut WidgetEventContext,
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
        ctx: &mut WidgetEventContext,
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
