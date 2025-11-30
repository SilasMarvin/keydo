use std::sync::Arc;

use ahash::AHashMap;
use keydo_server_common::BufferId;
use keydo_server_common::ClientEvent;
use keydo_server_common::KeydoServer;
use keydo_server_common::Notification;
use keydo_server_common::ServerResponse;
use tarpc::context;
use tokio::sync::RwLock;

use crate::buffer::Buffer;
use crate::server::handlers::handle_open;

mod handlers;

#[derive(Clone)]
pub struct KeydoServerImpl {
    pub buffers: Arc<RwLock<AHashMap<BufferId, Buffer>>>,
}

impl KeydoServer for KeydoServerImpl {
    // Each defined rpc generates an async fn that serves the RPC
    async fn hello(self, _: context::Context, name: String) -> String {
        format!("Hello, {name}!")
    }

    async fn handle_event(self, _: context::Context, event: ClientEvent) -> ServerResponse {
        let res = match event {
            ClientEvent::Open(url) => handle_open(&self, url).await,
        };

        match res {
            Ok(res) => res,
            Err(err) => ServerResponse::Notification(Notification::Error(err.to_string())),
        }
    }
}
