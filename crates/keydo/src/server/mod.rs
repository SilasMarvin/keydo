use std::sync::Arc;
use std::sync::OnceLock;

use keydo_core::window::WindowId;
use keydo_server_common::ClientEvent;
use keydo_server_common::KeydoServer;
use keydo_server_common::ServerResponse;
use tokio::sync::mpsc;
use tokio::sync::oneshot;

use crate::server::runner::InitReply;
use crate::server::runner::ServerMsg;

pub mod runner;

#[derive(Clone)]
pub struct KeydoServerHandle {
    tx: mpsc::UnboundedSender<ServerMsg>,
    window_id: Arc<OnceLock<WindowId>>,
}

impl KeydoServerHandle {
    pub fn new(tx: mpsc::UnboundedSender<ServerMsg>) -> Self {
        Self { tx, window_id: Arc::new(OnceLock::new()) }
    }

    fn window_id(&self) -> Result<WindowId, ServerResponse<()>> {
        self.window_id.get().copied().ok_or_else(|| {
            ServerResponse::Err("Not initialized. Call init before requests.".into())
        })
    }
}

impl KeydoServer for KeydoServerHandle {
    async fn init(
        self,
        _: tarpc::context::Context,
        width: u16,
        height: u16,
        callback_socket: std::path::PathBuf,
    ) -> ServerResponse<()> {
        let (reply_tx, reply_rx) = oneshot::channel();
        let msg = ServerMsg::Init { width, height, callback_socket, reply: reply_tx };
        if self.tx.send(msg).is_err() {
            return ServerResponse::Err("Server runner unavailable".into());
        }

        let InitReply { response, window_id } = match reply_rx.await {
            Ok(reply) => reply,
            Err(_) => {
                return ServerResponse::Err("Server runner dropped init reply".into());
            }
        };

        if let (ServerResponse::Ok(()), Some(window_id)) = (&response, window_id) {
            let _ = self.window_id.set(window_id);
        }

        response
    }

    async fn handle_event(
        self,
        _: tarpc::context::Context,
        event: ClientEvent,
    ) -> ServerResponse<()> {
        let window_id = match self.window_id() {
            Ok(id) => id,
            Err(err) => return err,
        };

        let (reply_tx, reply_rx) = oneshot::channel();
        let msg = ServerMsg::ClientEvent { window_id, event, reply: reply_tx };
        if self.tx.send(msg).is_err() {
            return ServerResponse::Err("Server runner unavailable".into());
        }

        match reply_rx.await {
            Ok(reply) => reply,
            Err(_) => ServerResponse::Err("Server runner dropped event reply".into()),
        }
    }

    async fn dispatch_action_command_line(
        self,
        _: tarpc::context::Context,
        window_id: WindowId,
        command_line: String,
    ) -> ServerResponse<()> {
        let (reply_tx, reply_rx) = oneshot::channel();
        let msg = ServerMsg::DispatchActionCommandLine { window_id, command_line, reply: reply_tx };
        if self.tx.send(msg).is_err() {
            return ServerResponse::Err("Server runner unavailable".into());
        }

        match reply_rx.await {
            Ok(reply) => reply,
            Err(_) => ServerResponse::Err("Server runner dropped action command line reply".into()),
        }
    }
}
