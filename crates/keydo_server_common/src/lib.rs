use std::path::PathBuf;

use keydo_core::action::request::ActionRequest;
use serde::Deserialize;
use serde::Serialize;

#[cfg(unix)]
fn socket_base_name() -> String {
    format!("keydo-{}", unsafe { libc::geteuid() })
}

#[cfg(not(unix))]
fn socket_base_name() -> String {
    "keydo".to_string()
}

pub fn get_socket_path(server_id: u64) -> PathBuf {
    // Include the user tag in the filename to avoid cross-user socket collisions in shared temp.
    let mut path = std::env::temp_dir();
    let prefix = socket_base_name();
    path.push(format!("{prefix}-{server_id}.sock"));
    path
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum ClientEvent {
    Term(crossterm::event::Event),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum ServerResponse<T> {
    Ok(T),
    Err(String),
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RenderResult {
    pub payload: RenderPayload,
    pub cursor: Option<keydo_core::window::CursorRenderInfo>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum RenderPayload {
    Full { buffer: ratatui::buffer::Buffer },
    Diff { area: ratatui::layout::Rect, updates: Vec<BufferCellUpdate> },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct BufferCellUpdate {
    pub x: u16,
    pub y: u16,
    pub cell: ratatui::buffer::Cell,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InitRequest {
    pub width: u16,
    pub height: u16,
    pub callback_socket: PathBuf,
    pub origin_window_id: Option<keydo_core::window::WindowId>,
    pub starting_action_requests: Vec<ActionRequest>,
}

#[tarpc::service]
pub trait KeydoServer {
    async fn init(request: InitRequest) -> ServerResponse<keydo_core::window::WindowId>;
    async fn handle_event(event: ClientEvent) -> ServerResponse<()>;
    async fn dispatch_action(
        window_id: keydo_core::window::WindowId,
        request: ActionRequest,
    ) -> ServerResponse<()>;
}

#[tarpc::service]
pub trait KeydoClient {
    async fn render(render: RenderResult);
    async fn exit();
    async fn write_terminal(bytes: Vec<u8>);
}
