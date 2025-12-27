use std::path::PathBuf;

use serde::Deserialize;
use serde::Serialize;
use url::Url;

pub fn get_socket_path(server_id: u32) -> PathBuf {
    let mut path = std::env::temp_dir();
    path.push(format!("keydo-{}.sock", server_id));
    path
}

// DELETE OPEN??? And have that fire only through the actions
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum ClientEvent {
    Open(Url),
    Term(crossterm::event::Event),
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
    async fn init(width: u16, height: u16, callback_socket: PathBuf) -> ServerResponse<()>;
    async fn handle_event(event: ClientEvent) -> ServerResponse<()>;
    async fn dispatch_action_command_line(
        window_id: keydo_core::window::WindowId,
        command_line: String,
    ) -> ServerResponse<()>;
}

#[tarpc::service]
pub trait KeydoClient {
    async fn render(render: RenderResult);
    async fn exit();
}
