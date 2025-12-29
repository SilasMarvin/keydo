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
    CommandLine(CommandLineRequest),
    TypedPlugin(TypedPluginRequest),
    TypedWidget(TypedWidgetRequest),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CommandLineRequest {
    command_line: String,
    dispatch: Option<keydo_core::action::WidgetDispatch>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TypedPluginRequest {
    action: String,
    params: serde_json::Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TypedWidgetRequest {
    action: String,
    params: serde_json::Value,
    dispatch: Option<keydo_core::action::WidgetDispatch>,
}

impl ActionRequest {
    pub fn command_line(
        command_line: impl Into<String>,
        dispatch: Option<keydo_core::action::WidgetDispatch>,
    ) -> Self {
        Self::CommandLine(CommandLineRequest::new(command_line, dispatch))
    }

    pub fn typed<A, P>(params: P) -> anyhow::Result<Self>
    where
        A: keydo_core::action::KeydoAction,
        A::Target: keydo_core::action::PluginTargetOf,
        A::Params: serde::Serialize,
        P: Into<A::Params>,
    {
        Ok(Self::TypedPlugin(TypedPluginRequest::new::<A, P>(params)?))
    }

    pub fn typed_widget<A, P>(
        params: P,
        dispatch: Option<keydo_core::action::WidgetDispatch>,
    ) -> anyhow::Result<Self>
    where
        A: keydo_core::action::KeydoAction,
        A::Target: keydo_core::action::WidgetTargetOf,
        A::Params: serde::Serialize,
        P: Into<A::Params>,
    {
        Ok(Self::TypedWidget(TypedWidgetRequest::new::<A, P>(params, dispatch)?))
    }
}

impl CommandLineRequest {
    pub fn new(
        command_line: impl Into<String>,
        dispatch: Option<keydo_core::action::WidgetDispatch>,
    ) -> Self {
        Self { command_line: command_line.into(), dispatch }
    }

    pub fn command_line(&self) -> &str {
        &self.command_line
    }

    pub fn dispatch(&self) -> Option<keydo_core::action::WidgetDispatch> {
        self.dispatch
    }
}

impl TypedPluginRequest {
    pub fn new<A, P>(params: P) -> anyhow::Result<Self>
    where
        A: keydo_core::action::KeydoAction,
        A::Target: keydo_core::action::PluginTargetOf,
        A::Params: serde::Serialize,
        P: Into<A::Params>,
    {
        let params = params.into();
        Ok(Self { action: A::ID.to_string(), params: serde_json::to_value(params)? })
    }

    pub fn action(&self) -> &str {
        &self.action
    }

    pub fn params(&self) -> &serde_json::Value {
        &self.params
    }
}

impl TypedWidgetRequest {
    pub fn new<A, P>(
        params: P,
        dispatch: Option<keydo_core::action::WidgetDispatch>,
    ) -> anyhow::Result<Self>
    where
        A: keydo_core::action::KeydoAction,
        A::Target: keydo_core::action::WidgetTargetOf,
        A::Params: serde::Serialize,
        P: Into<A::Params>,
    {
        let params = params.into();
        Ok(Self { action: A::ID.to_string(), params: serde_json::to_value(params)?, dispatch })
    }

    pub fn action(&self) -> &str {
        &self.action
    }

    pub fn params(&self) -> &serde_json::Value {
        &self.params
    }

    pub fn dispatch(&self) -> Option<keydo_core::action::WidgetDispatch> {
        self.dispatch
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
