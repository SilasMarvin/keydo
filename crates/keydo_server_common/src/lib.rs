use std::path::PathBuf;

use serde::Deserialize;
use serde::Serialize;

pub fn get_socket_path(server_id: u32) -> PathBuf {
    let mut path = std::env::temp_dir();
    path.push(format!("keydo-{}.sock", server_id));
    path
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum ClientEvent {
    Term(crossterm::event::Event),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum ActionRequest {
    CommandLine {
        command_line: String,
        dispatch: Option<keydo_core::action::ActionDispatch>,
    },
    Typed {
        action: String,
        params: serde_json::Value,
        dispatch: Option<keydo_core::action::ActionDispatch>,
    },
}

impl ActionRequest {
    pub fn from_typed<A, P>(params: P) -> anyhow::Result<Self>
    where
        A: keydo_core::action::KeydoAction,
        A::Params: serde::Serialize,
        P: Into<A::Params>,
    {
        let params = params.into();
        Ok(Self::Typed {
            action: A::ID.to_string(),
            params: serde_json::to_value(params)?,
            dispatch: None,
        })
    }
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
    async fn init(
        width: u16,
        height: u16,
        callback_socket: PathBuf,
    ) -> ServerResponse<keydo_core::window::WindowId>;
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
}
