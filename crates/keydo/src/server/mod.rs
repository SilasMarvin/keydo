use std::sync::Arc;

use ahash::AHashMap;
use keydo_core::action::ActionInvocation;
use keydo_core::action::ActionRegistry;
use keydo_core::buffer::BufferMap;
use keydo_core::event::Event;
use keydo_core::event::EventQueue;
use keydo_core::keymap::KeyChord;
use keydo_core::keymap::KeybindExecutionContext;
use keydo_core::keymap::KeymapRegistry;
use keydo_core::mode::ModeId;
use keydo_core::plugin::RunnablePlugin;
use keydo_core::plugin::context::PluginExecutionContext;
use keydo_core::settings::GlobalSettings;
use keydo_core::tui::widget::FocusRenderContext;
use keydo_core::tui::widget::InputContext;
use keydo_core::tui::widget::RenderContext;
use keydo_core::tui::widget::WidgetRenderInfo;
use keydo_core::window::ActiveWidget;
use keydo_core::window::Window;
use keydo_core::window::WindowOpened;
use keydo_core::window::WindowSnapshot;
use keydo_server_common::ClientEvent;
use keydo_server_common::KeydoServer;
use keydo_server_common::ServerEventResponse;
use keydo_server_common::ServerResponse;
use parking_lot::Mutex;
use parking_lot::RwLock;
use ratatui::layout::Rect;
use tarpc::context;

use crate::server::handlers::handle_open;
use crate::server::handlers::handle_term;

mod handlers;
mod utils;

pub struct LocalKeydoState {
    pub window: Window,
    pub pending_keys: Vec<KeyChord>,
}

#[derive(Clone)]
pub struct KeydoServerImpl {
    pub buffers: Arc<RwLock<BufferMap>>,
    pub local_state: Arc<RwLock<Option<LocalKeydoState>>>,
    pub plugins: Arc<Mutex<Vec<Box<dyn RunnablePlugin>>>>,
    pub settings: Arc<GlobalSettings>,
    pub actions: Arc<ActionRegistry>,
    pub keymaps: Arc<KeymapRegistry>,
}

impl KeydoServerImpl {
    pub fn new(
        plugins: Arc<Mutex<Vec<Box<dyn RunnablePlugin>>>>,
        settings: Arc<GlobalSettings>,
        actions: Arc<ActionRegistry>,
        keymaps: Arc<KeymapRegistry>,
    ) -> Self {
        Self {
            buffers: Arc::new(RwLock::new(AHashMap::new())),
            local_state: Arc::new(RwLock::new(None)),
            plugins,
            settings,
            actions,
            keymaps,
        }
    }

    pub fn clone_with_new_local_state(&self) -> Self {
        Self {
            buffers: self.buffers.clone(),
            local_state: Arc::new(RwLock::new(None)),
            plugins: self.plugins.clone(),
            settings: self.settings.clone(),
            actions: self.actions.clone(),
            keymaps: self.keymaps.clone(),
        }
    }

    /// Processes a single event, running all plugin and window handlers for it.
    pub fn process_event(
        &mut self,
        event: &Event,
        event_ctx: &mut EventQueue,
        action_queue: &mut keydo_core::action::ActionQueue,
    ) -> anyhow::Result<()> {
        let mut buffers = self.buffers.write();
        let mut local_state = self.local_state.write();
        let local_state = local_state.as_mut().unwrap();

        {
            let mut plugin_ctx = PluginExecutionContext::new(
                &mut local_state.window,
                &mut buffers,
                self.settings.as_ref(),
                event_ctx,
                action_queue,
                self.actions.as_ref(),
            );
            for plugin in self.plugins.lock().iter_mut() {
                plugin.handle_event(event.event_type, &*event.payload, &mut plugin_ctx)?;
            }
        }

        local_state.window.dispatch_widget_event(
            event,
            &mut buffers,
            self.settings.as_ref(),
            event_ctx,
            action_queue,
            self.actions.as_ref(),
        )?;

        Ok(())
    }

    pub fn dispatch_invocation(
        &mut self,
        invocation: &ActionInvocation,
        event_ctx: &mut EventQueue,
        action_queue: &mut keydo_core::action::ActionQueue,
    ) -> anyhow::Result<()> {
        let registered = self
            .actions
            .get(&invocation.action)
            .ok_or_else(|| anyhow::anyhow!("Unknown action {:?}", invocation.action))?;

        tracing::error!(
            "dispatch: action {:?} dispatch={:?}",
            invocation.action,
            invocation.dispatch
        );

        let mut buffers = self.buffers.write();
        let mut local_state = self.local_state.write();
        let local_state = local_state.as_mut().ok_or_else(|| {
            anyhow::anyhow!("Not initialized. Call init before making other requests.")
        })?;

        let payload = {
            let mut keybind_ctx = KeybindExecutionContext::new(
                &mut local_state.window,
                &mut buffers,
                self.settings.as_ref(),
                event_ctx,
                action_queue,
                self.actions.as_ref(),
            );
            invocation.params.evaluate(&mut keybind_ctx)
        };

        if payload.as_ref().type_id() != registered.params_type {
            return Err(anyhow::anyhow!(
                "Payload type mismatch for action {:?}",
                invocation.action
            ));
        }

        match &registered.kind {
            keydo_core::action::ActionKind::Plugin => {
                let mut plugin_ctx = PluginExecutionContext::new(
                    &mut local_state.window,
                    &mut buffers,
                    self.settings.as_ref(),
                    event_ctx,
                    action_queue,
                    self.actions.as_ref(),
                );

                for plugin in self.plugins.lock().iter_mut() {
                    if plugin.handle_action(
                        &invocation.action,
                        payload.as_ref(),
                        &mut plugin_ctx,
                    )? {
                        return Ok(());
                    }
                }

                Ok(())
            }
            keydo_core::action::ActionKind::Widget { handler, bindings } => {
                // TODO: When evaluating the TODO in the window.rs for the public interface this is
                // a prime place to look. This is awkward and we can improve the window api to
                // reduce the error possibilities here and the general noise

                let target = match invocation.dispatch {
                    keydo_core::action::ActionDispatch::Focused => {
                        local_state.window.focused_widget()?
                    }
                    keydo_core::action::ActionDispatch::Main => {
                        let id = local_state
                            .window
                            .main_widget_id()
                            .ok_or_else(|| anyhow::anyhow!("Main widget not set"))?;
                        local_state.window.active_widget(id)?
                    }
                    keydo_core::action::ActionDispatch::FocusStackMostRecent => {
                        local_state.window.focus_stack_most_recent()?
                    }
                    keydo_core::action::ActionDispatch::Plugin => {
                        anyhow::bail!(
                            "Dispatch strategy Plugin is invalid for widget action {:?}",
                            invocation.action
                        );
                    }
                };

                if !bindings
                    .iter()
                    .any(|ctx| ctx.widget_type == target.widget_type && ctx.mode == target.mode)
                {
                    anyhow::bail!(
                        "Widget action {:?} invoked in wrong context (mode {:?}, widget {:?})",
                        invocation.action,
                        target.mode,
                        target.widget_type
                    );
                }

                let snapshot = WindowSnapshot::new(&local_state.window);
                let mut commands = Vec::new();
                let mut widget_ctx = InputContext::new(
                    &mut buffers,
                    snapshot,
                    &mut commands,
                    self.settings.as_ref(),
                    event_ctx,
                    action_queue,
                    self.actions.as_ref(),
                );

                let Some(widget) = local_state.window.get_widget_node_mut(target.id) else {
                    local_state.window.modes.remove_widget(target.id);
                    anyhow::bail!(
                        "Widget action target widget {:?} not found for invocation {:?}",
                        target.id,
                        invocation.action
                    );
                };

                let Some(widget) = widget.as_focus_mut() else {
                    local_state.window.modes.remove_widget(target.id);
                    anyhow::bail!(
                        "Widget action target widget {:?} is not focusable for invocation {:?}",
                        target.id,
                        invocation.action
                    );
                };

                (handler)(widget, target.id, payload.as_ref(), &mut widget_ctx)?;
                local_state.window.apply_commands(
                    &mut commands,
                    &mut buffers,
                    self.settings.as_ref(),
                    event_ctx,
                )?;

                if local_state.window.get_widget_node(target.id).is_none() {
                    local_state.window.modes.remove_widget(target.id);
                }

                Ok(())
            }
        }
    }

    fn process_queues(
        &mut self,
        initial_events: EventQueue,
        initial_actions: keydo_core::action::ActionQueue,
    ) -> Result<(), String> {
        let mut action_queue = initial_actions.into_queue();
        let mut event_queue = initial_events.into_queue();

        while !event_queue.is_empty() || !action_queue.is_empty() {
            if let Some(event) = event_queue.pop_front() {
                let mut subsequent_context = EventQueue::new();
                let mut subsequent_actions = keydo_core::action::ActionQueue::new();
                if let Err(err) =
                    self.process_event(&event, &mut subsequent_context, &mut subsequent_actions)
                {
                    return Err(format!("Failed to process event {:?}: {err:#}", event.event_type));
                }

                // Enqueue any new events produced.
                event_queue.extend(subsequent_context.drain_iter());
                // Enqueue actions produced while handling this event.
                action_queue.extend(subsequent_actions.drain());
            } else if let Some(action) = action_queue.pop_front() {
                let mut action_ctx = EventQueue::new();
                let mut nested_actions = keydo_core::action::ActionQueue::new();
                if let Err(err) =
                    self.dispatch_invocation(&action, &mut action_ctx, &mut nested_actions)
                {
                    return Err(format!("Failed to dispatch action {:?}: {err:#}", action.action));
                }
                let produced_events: Vec<_> = action_ctx.drain_iter().collect();
                let produced_actions: Vec<_> = nested_actions.drain().into_iter().collect();
                tracing::error!(
                    "dispatch: action {:?} completed; queued {} events, {} actions",
                    action.action,
                    produced_events.len(),
                    produced_actions.len()
                );
                event_queue.extend(produced_events);
                action_queue.extend(produced_actions);
            }
        }
        Ok(())
    }

    fn do_render(
        &mut self,
    ) -> Result<(ratatui::buffer::Buffer, Option<keydo_core::window::CursorRenderInfo>), String>
    {
        let Some(local_state) = &mut *self.local_state.write() else {
            return Err("Not initialized. Call init before making other requests.".to_string());
        };

        let area =
            Rect { x: 0, y: 0, width: local_state.window.width, height: local_state.window.height };
        let mut buffer = ratatui::buffer::Buffer::empty(area);

        let buffers = self.buffers.read();
        let snapshot = keydo_core::window::WindowSnapshot::new(&local_state.window);
        let initial_focus = snapshot
            .focused_widget
            .or(snapshot.main_widget)
            .or_else(|| {
                local_state
                    .window
                    .focus_stack
                    .last()
                    .copied()
                    .and_then(|id| local_state.window.active_widget(id).ok())
            })
            .unwrap_or_else(|| ActiveWidget {
                id: 0,
                widget_type: std::any::TypeId::of::<()>(),
                mode: ModeId::new("core.unknown"),
            });
        let mut render_ctx = RenderContext::new(
            &*buffers,
            snapshot.clone(),
            self.settings.as_ref(),
            WidgetRenderInfo { id: initial_focus.id, widget_type: initial_focus.widget_type },
        );
        let mut focus_ctx =
            FocusRenderContext::new(&*buffers, snapshot, self.settings.as_ref(), initial_focus);
        let cursor = local_state.window.render(&mut buffer, area, &mut render_ctx, &mut focus_ctx);

        Ok((buffer, cursor))
    }
}

impl KeydoServer for KeydoServerImpl {
    async fn init(mut self, _: context::Context, width: u16, height: u16) -> ServerResponse<()> {
        let window = Window::new(width, height);
        let window_id = window.id;

        *self.local_state.write() = Some(LocalKeydoState { window, pending_keys: Vec::new() });

        // Fire the initial `WindowOpened` event.
        let mut event_ctx = EventQueue::new();
        let action_queue = keydo_core::action::ActionQueue::new();
        event_ctx.fire::<WindowOpened>(window_id);

        // Process the event and any resulting plugin actions.
        if let Err(e) = self.process_queues(event_ctx, action_queue) {
            ServerResponse::Err(e)
        } else {
            ServerResponse::Ok(())
        }
    }

    async fn render(
        mut self,
        _: context::Context,
    ) -> ServerResponse<keydo_server_common::RenderResult> {
        match self.do_render() {
            Ok((buffer, cursor)) => {
                ServerResponse::Ok(keydo_server_common::RenderResult { buffer, cursor })
            }
            Err(err) => ServerResponse::Err(err),
        }
    }

    async fn handle_event(
        mut self,
        _: context::Context,
        event: ClientEvent,
    ) -> ServerResponse<ServerEventResponse> {
        let mut event_ctx = EventQueue::new();
        let mut action_queue = keydo_core::action::ActionQueue::new();

        // Perform the specific action, which will populate the action context
        // with any initial events that need to be processed.
        let handler_result = match event {
            ClientEvent::Open(url) => {
                handle_open(&mut self, url, &mut event_ctx, &mut action_queue).await
            }
            ClientEvent::Term(term_event) => {
                handle_term(&mut self, term_event, &mut event_ctx, &mut action_queue).await
            }
        };

        // If the handler itself failed, report that immediately.
        if let Err(err) = handler_result {
            return ServerResponse::Err(err.to_string());
        }

        // Now, run the event loop to process all resulting events and actions.
        if let Err(e) = self.process_queues(event_ctx, action_queue) {
            return ServerResponse::Err(e);
        }

        match self.do_render() {
            Ok((buffer, cursor)) => {
                ServerResponse::Ok(ServerEventResponse::ReDraw(keydo_server_common::RenderResult {
                    buffer,
                    cursor,
                }))
            }
            Err(err) => ServerResponse::Err(err),
        }
    }
}
