use std::io;
use std::sync::Arc;
use std::sync::OnceLock;
use std::time::Duration;

use futures::StreamExt;
use keydo_core::action::request::ActionRequest;
use keydo_core::engine::EngineError;
use keydo_core::engine::EngineHandle;
use keydo_core::engine::WindowRequest;
use keydo_server_common::ClientEvent;
use keydo_server_common::InitRequest;
use keydo_server_common::KeydoServer;
use keydo_server_common::ServerResponse;
use keydo_stdx::error::with_causes;
use keydo_types::WindowId;
use tarpc::serde_transport;
use tarpc::server::Channel;
use tokio::net::UnixListener;
use tokio::net::UnixStream;
use tokio::task::JoinSet;
use tokio::time::sleep;
use tokio_serde::formats::MessagePack;
use tracing::Instrument;

use crate::server::client::RpcWindowClient;

mod client;

/// How long a server waits for its first client. The `kdc` that started it may have gone already,
/// because its pane closed or the server took too long to start.
const FIRST_CLIENT_TIMEOUT: Duration = Duration::from_secs(5);

/// Serves each client that connects to `listener`, until accepting one fails, every client that
/// connected has gone, or none has connected within [`FIRST_CLIENT_TIMEOUT`].
pub(crate) async fn accept(listener: &UnixListener, engine: &EngineHandle) -> io::Result<()> {
    let mut connections = JoinSet::new();
    let first_client_timeout = sleep(FIRST_CLIENT_TIMEOUT);
    tokio::pin!(first_client_timeout);
    loop {
        tokio::select! {
            accepted = listener.accept() => {
                let (stream, _) = accepted?;
                connections.spawn(serve_connection(stream, engine.clone()));
            }
            finished = connections.join_next(), if !connections.is_empty() => {
                if let Some(Err(err)) = finished {
                    tracing::error!("Could not serve a client: {}", with_causes(&err));
                }
                if connections.is_empty() {
                    return Ok(());
                }
            }
            () = &mut first_client_timeout, if connections.is_empty() => {
                tracing::warn!("Stopping, as no client connected in {FIRST_CLIENT_TIMEOUT:?}");
                return Ok(());
            }
        }
    }
}

/// Answers one client's calls until it disconnects, then closes the window it opened.
async fn serve_connection(stream: UnixStream, engine: EngineHandle) {
    let window_id = Arc::new(OnceLock::new());
    let server = RpcServer::new(engine.clone(), Arc::clone(&window_id));
    let codec = tokio_util::codec::LengthDelimitedCodec::builder();
    let transport = serde_transport::new(codec.new_framed(stream), MessagePack::default());
    tarpc::server::BaseChannel::with_defaults(transport)
        .execute(server.serve())
        .for_each_concurrent(None, std::convert::identity)
        .await;
    if let Some(&window_id) = window_id.get() {
        let _ = engine.close_window(window_id);
    }
}

/// Serves one client's connection, forwarding its calls to the engine.
#[derive(Clone)]
struct RpcServer {
    engine: EngineHandle,
    window_id: Arc<OnceLock<WindowId>>,
}

impl RpcServer {
    fn new(engine: EngineHandle, window_id: Arc<OnceLock<WindowId>>) -> Self {
        Self { engine, window_id }
    }

    fn current_window_id(&self) -> Result<WindowId, ServerResponse<()>> {
        self.window_id.get().copied().ok_or_else(|| {
            ServerResponse::Err("The connection has no window yet; open one with init first".into())
        })
    }
}

/// What a client is told when the engine did not take its call.
fn refused<T>(err: EngineError) -> ServerResponse<T> {
    ServerResponse::Err(with_causes(&err))
}

impl KeydoServer for RpcServer {
    async fn init(
        self,
        _: tarpc::context::Context,
        request: InitRequest,
    ) -> ServerResponse<WindowId> {
        let InitRequest {
            width,
            height,
            callback_socket,
            client_env,
            origin_window_id,
            starting_actions,
        } = request;
        let starting_actions =
            starting_actions.into_iter().map(ActionRequest::command_line).collect();
        let span = tracing::info_span!(
            "open_window",
            width,
            height,
            callback_socket = %callback_socket.display()
        );
        let open = async move {
            let client = match RpcWindowClient::connect(&callback_socket).await {
                Ok(client) => client,
                Err(err) => {
                    let message = with_causes(&err);
                    tracing::error!("{message}");
                    return ServerResponse::Err(message);
                }
            };
            let mut window = WindowRequest::new(width, height, client)
                .with_client_env(client_env)
                .with_starting_actions(starting_actions);
            if let Some(origin_window_id) = origin_window_id {
                window = window.with_origin(origin_window_id);
            }
            let window_id = match self.engine.open_window(window).await {
                Ok(window_id) => window_id,
                Err(err) => return refused(err),
            };
            let _ = self.window_id.set(window_id);
            ServerResponse::Ok(window_id)
        };
        open.instrument(span).await
    }

    async fn handle_event(
        self,
        _: tarpc::context::Context,
        event: ClientEvent,
    ) -> ServerResponse<()> {
        let window_id = match self.current_window_id() {
            Ok(id) => id,
            Err(err) => return err,
        };

        let ClientEvent::Term(event) = event;
        match self.engine.input(window_id, event) {
            Ok(()) => ServerResponse::Ok(()),
            Err(err) => refused(err),
        }
    }

    // Dispatch action is fire-and-forget; validation happens in the engine.
    async fn dispatch_action(
        self,
        _: tarpc::context::Context,
        window_id: WindowId,
        command_line: String,
    ) -> ServerResponse<()> {
        let request = ActionRequest::command_line(command_line);
        match self.engine.dispatch_request_in(window_id, request) {
            Ok(()) => ServerResponse::Ok(()),
            Err(err) => refused(err),
        }
    }
}

#[cfg(test)]
mod tests;
