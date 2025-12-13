use std::any::TypeId;

use ahash::AHashMap;

use crate::buffer::BufferMap;
use crate::event::ActionContext;
use crate::event::Event;
use crate::plugin::PluginResult;
use crate::settings::GlobalSettings;
use crate::term::TerminalEvent;
use crate::term::TerminalInput;
use crate::tui::widget::WidgetEventContext;
use crate::tui::widget::WidgetId;
use crate::window::Window;
use crate::window::commands::WindowCommand;
use crate::window::listener::RunnableEventListener;
use crate::window::snapshot::WindowSnapshot;

pub struct WindowRuntime {
    listeners: AHashMap<TypeId, Vec<(WidgetId, Box<dyn RunnableEventListener>)>>,
}

impl WindowRuntime {
    pub fn new() -> Self {
        Self { listeners: AHashMap::default() }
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
        commands: &mut Vec<WindowCommand>,
    ) -> PluginResult {
        let snapshot = WindowSnapshot::new(window);
        let mut ctx = WidgetEventContext::new(buffers, snapshot, commands, settings);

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
        commands: &mut Vec<WindowCommand>,
        window: &mut Window,
        buffers: &mut BufferMap,
        settings: &GlobalSettings,
        actions: &mut ActionContext,
    ) -> PluginResult {
        for command in commands.drain(..) {
            match command {
                WindowCommand::AddDocked { widget_id, widget, position, size, priority } => {
                    window.add_docked_widget_with_id(widget_id, widget, position, size, priority);
                }
                WindowCommand::AddFloating { widget_id, widget, z_index, area_calc } => {
                    window.add_floating_widget_with_id(widget_id, widget, z_index, area_calc);
                }
                WindowCommand::SetMain { widget_id, widget } => {
                    window.set_main_widget(widget_id, widget);
                }
                WindowCommand::RemoveWidget { widget_id } => {
                    window.remove_widget(widget_id);
                }
                WindowCommand::SetFocus { widget_id } => {
                    window.set_focus(widget_id);
                }
                WindowCommand::ClearFocus => {
                    window.clear_focus();
                }
                WindowCommand::RegisterListener { event_type, widget_id, listener } => {
                    self.listeners.entry(event_type).or_default().push((widget_id, listener));
                }
                WindowCommand::UnregisterListener { event_type, widget_id } => {
                    if let Some(listeners) = self.listeners.get_mut(&event_type) {
                        listeners.retain(|(id, _)| *id != widget_id);
                    }
                }
                WindowCommand::SetActiveBuffer { buffer_id } => {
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
