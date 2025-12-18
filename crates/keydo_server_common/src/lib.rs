use std::path::PathBuf;

use serde::Deserialize;
use serde::Serialize;
use url::Url;

pub fn get_socket_path(server_id: u32) -> PathBuf {
    let mut path = std::env::temp_dir();
    path.push(format!("keydo-{}.sock", server_id));
    path
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum ClientEvent {
    Open(Url),
    Term(crossterm::event::Event),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum Notification {
    Info(String),
    Warning(String),
    Error(String),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum ServerEventResponse {
    Nop,
    ReDraw(RenderResult),
    Exit,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum ServerResponse<T> {
    Ok(T),
    Err(String),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RenderResult {
    pub buffer: ratatui::buffer::Buffer,
    pub cursor: Option<keydo_core::window::CursorRenderInfo>,
}

#[tarpc::service]
pub trait KeydoServer {
    async fn init(width: u16, height: u16) -> ServerResponse<()>;
    async fn handle_event(event: ClientEvent) -> ServerResponse<ServerEventResponse>;
    async fn render() -> ServerResponse<RenderResult>;
}
