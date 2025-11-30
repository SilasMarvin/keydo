use std::path::PathBuf;

use serde::Deserialize;
use serde::Serialize;
use url::Url;

pub fn get_socket_path(server_id: u32) -> PathBuf {
    let mut path = std::env::temp_dir();
    path.push(format!("keydo-{}.sock", server_id));
    path
}

pub type BufferId = u64;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum ClientEvent {
    Open(Url),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum Notification {
    Info(String),
    Warning(String),
    Error(String),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum ServerResponse {
    CreatedBuffer(BufferId),
    ClosedBuffer(BufferId),
    Notification(Notification),
}

#[tarpc::service]
pub trait KeydoServer {
    async fn handle_event(event: ClientEvent) -> ServerResponse;
    async fn hello(name: String) -> String;
}
