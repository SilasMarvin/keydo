use std::sync::Arc;

use ahash::AHashMap;
use keydo_core::buffer::Buffer;
use keydo_core::buffer::BufferId;
use keydo_core::window::Window;
use keydo_server_common::ClientEvent;
use keydo_server_common::KeydoServer;
use keydo_server_common::ServerEventResponse;
use keydo_server_common::ServerResponse;
use parking_lot::Mutex;
use parking_lot::RwLock;
use ratatui::layout::Rect;
use tarpc::context;

use crate::plugin::RunnablePlugin;
use crate::server::handlers::handle_open;
use crate::server::handlers::handle_term;

mod handlers;
mod utils;

pub struct LocalKeydoState {
    window: Window,
}

#[derive(Clone)]
pub struct KeydoServerImpl {
    pub buffers: Arc<RwLock<AHashMap<BufferId, Arc<RwLock<Buffer>>>>>,
    pub local_state: Arc<RwLock<Option<LocalKeydoState>>>,
    pub plugins: Arc<Mutex<Vec<Box<dyn RunnablePlugin>>>>,
}

impl KeydoServerImpl {
    pub fn new(plugins: Arc<Mutex<Vec<Box<dyn RunnablePlugin>>>>) -> Self {
        Self {
            buffers: Arc::new(RwLock::new(AHashMap::new())),
            local_state: Arc::new(RwLock::new(None)),
            plugins,
        }
    }

    pub fn clone_with_new_local_state(&self) -> Self {
        Self {
            buffers: self.buffers.clone(),
            local_state: Arc::new(RwLock::new(None)),
            plugins: self.plugins.clone(),
        }
    }
}

impl KeydoServer for KeydoServerImpl {
    async fn init(self, _: context::Context, width: u16, height: u16) {
        let window = Window::new(width, height);

        *self.local_state.write() = Some(LocalKeydoState { window });
    }

    async fn render(self, _: context::Context) -> ServerResponse<ratatui::buffer::Buffer> {
        let Some(local_state) = &mut *self.local_state.write() else {
            return ServerResponse::Err(
                "Not initialized. Call init before making other requests.".to_string(),
            );
        };

        let area =
            Rect { x: 0, y: 0, width: local_state.window.width, height: local_state.window.height };
        let mut buffer = ratatui::buffer::Buffer::empty(area);
        local_state.window.render(&mut buffer, area);

        ServerResponse::Ok(buffer)
    }

    async fn handle_event(
        mut self,
        _: context::Context,
        event: ClientEvent,
    ) -> ServerResponse<ServerEventResponse> {
        let res = match event {
            ClientEvent::Open(url) => handle_open(&mut self, url).await,
            ClientEvent::Term(term_event) => handle_term(&self, term_event).await,
        };

        match res {
            Ok(res) => ServerResponse::Ok(res),
            Err(err) => ServerResponse::Err(err.to_string()),
        }
    }
}
