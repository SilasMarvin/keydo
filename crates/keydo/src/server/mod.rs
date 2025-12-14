use std::collections::VecDeque;
use std::sync::Arc;

use ahash::AHashMap;
use keydo_core::action::ActionRegistry;
use keydo_core::buffer::BufferMap;
use keydo_core::event::Event;
use keydo_core::event::EventContext;
use keydo_core::keymap::KeyChord;
use keydo_core::keymap::KeymapRegistry;
use keydo_core::mode::ModeId;
use keydo_core::mode::ModeStack;
use keydo_core::plugin::RunnablePlugin;
use keydo_core::plugin::context::PluginContext;
use keydo_core::settings::GlobalSettings;
use keydo_core::tui::widget::WidgetRenderContext;
use keydo_core::window::Window;
use keydo_core::window::WindowOpened;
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
    pub modes: ModeStack,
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
    pub default_mode: ModeId,
}

impl KeydoServerImpl {
    pub fn new(
        plugins: Arc<Mutex<Vec<Box<dyn RunnablePlugin>>>>,
        settings: Arc<GlobalSettings>,
        actions: Arc<ActionRegistry>,
        keymaps: Arc<KeymapRegistry>,
        default_mode: ModeId,
    ) -> Self {
        Self {
            buffers: Arc::new(RwLock::new(AHashMap::new())),
            local_state: Arc::new(RwLock::new(None)),
            plugins,
            settings,
            actions,
            keymaps,
            default_mode,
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
            default_mode: self.default_mode.clone(),
        }
    }

    /// Processes a single event, running all plugin and window handlers for it.
    pub fn process_event(
        &mut self,
        event: &Event,
        event_ctx: &mut EventContext,
    ) -> anyhow::Result<()> {
        let mut buffers = self.buffers.write();
        let mut local_state = self.local_state.write();
        let local_state = local_state.as_mut().unwrap();

        {
            let mut plugin_ctx = PluginContext::new(
                &mut local_state.window,
                &mut buffers,
                self.settings.as_ref(),
                event_ctx,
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
        )?;

        Ok(())
    }

    /// Takes an action context containing initial events and processes them
    /// and any subsequent, cascading events until the queue is empty.
    fn process_event_queue(&mut self, mut initial_ctx: EventContext) -> Result<(), String> {
        let mut event_queue = VecDeque::new();
        event_queue.extend(initial_ctx.drain_events());

        while let Some(event) = event_queue.pop_front() {
            let mut subsequent_context = EventContext::new();
            if self.process_event(&event, &mut subsequent_context).is_err() {
                return Err("Failed to process event".to_string());
            }

            event_queue.extend(subsequent_context.drain_events());
        }
        Ok(())
    }

    fn do_render(&mut self) -> Result<ratatui::buffer::Buffer, String> {
        let Some(local_state) = &mut *self.local_state.write() else {
            return Err("Not initialized. Call init before making other requests.".to_string());
        };

        let area =
            Rect { x: 0, y: 0, width: local_state.window.width, height: local_state.window.height };
        let mut buffer = ratatui::buffer::Buffer::empty(area);

        let buffers = self.buffers.read();
        let widget_ctx = WidgetRenderContext {
            buffers: &*buffers,
            window_id: local_state.window.id,
            window_size: (local_state.window.width, local_state.window.height),
            settings: self.settings.as_ref(),
        };
        local_state.window.render(&mut buffer, area, widget_ctx);

        Ok(buffer)
    }
}

impl KeydoServer for KeydoServerImpl {
    async fn init(mut self, _: context::Context, width: u16, height: u16) -> ServerResponse<()> {
        let window = Window::new(width, height);
        let window_id = window.id;

        let modes = ModeStack::new(self.default_mode.clone());

        *self.local_state.write() = Some(LocalKeydoState { window, modes, pending_keys: Vec::new() });

        // Fire the initial `WindowOpened` event.
        let mut event_ctx = EventContext::new();
        event_ctx.fire::<WindowOpened>(window_id);

        // Process the event and any resulting plugin actions.
        if let Err(e) = self.process_event_queue(event_ctx) {
            ServerResponse::Err(e)
        } else {
            ServerResponse::Ok(())
        }
    }

    async fn render(mut self, _: context::Context) -> ServerResponse<ratatui::buffer::Buffer> {
        match self.do_render() {
            Ok(buffer) => ServerResponse::Ok(buffer),
            Err(err) => ServerResponse::Err(err),
        }
    }

    async fn handle_event(
        mut self,
        _: context::Context,
        event: ClientEvent,
    ) -> ServerResponse<ServerEventResponse> {
        let mut event_ctx = EventContext::new();

        // Perform the specific action, which will populate the action context
        // with any initial events that need to be processed.
        let handler_result = match event {
            ClientEvent::Open(url) => handle_open(&mut self, url, &mut event_ctx).await,
            ClientEvent::Term(term_event) => {
                handle_term(&mut self, term_event, &mut event_ctx).await
            }
        };

        // If the handler itself failed, report that immediately.
        if let Err(err) = handler_result {
            return ServerResponse::Err(err.to_string());
        }

        // Now, run the event loop to process all resulting events.
        if let Err(e) = self.process_event_queue(event_ctx) {
            return ServerResponse::Err(e);
        }

        match self.do_render() {
            Ok(buffer) => ServerResponse::Ok(ServerEventResponse::ReDraw(buffer)),
            Err(err) => ServerResponse::Err(err),
        }
    }
}
