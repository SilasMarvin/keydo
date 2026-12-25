//! Reaches a window's client over its callback socket.

use std::path::Path;
use std::path::PathBuf;

use keydo_core::engine::ClientFuture;
use keydo_core::engine::Frame;
use keydo_core::engine::WindowClient;
use keydo_core::tui::widget::cursor::CursorStyle;
use keydo_core::window::CursorRenderInfo;
use keydo_core::window::PrimaryCursor;
use keydo_server_common::BufferCellUpdate;
use keydo_server_common::Cursor;
use keydo_server_common::CursorShape;
use keydo_server_common::KeydoClientClient;
use keydo_server_common::RenderPayload;
use keydo_server_common::RenderResult;
use ratatui::buffer::Buffer;
use snafu::Snafu;
use tarpc::client;
use tarpc::context;
use tarpc::serde_transport;
use tokio::net::UnixStream;
use tokio_serde::formats::MessagePack;

#[derive(Debug, Snafu)]
#[snafu(display("Could not connect to the callback socket {}", path.display()))]
pub(crate) struct ConnectError {
    path: PathBuf,
    source: std::io::Error,
}

/// A window's client over tarpc, sending each frame as the cells changed since the last.
pub(crate) struct RpcWindowClient {
    client: KeydoClientClient,
    /// The frame the client was last sent, to diff the next against.
    last_buffer: Option<Buffer>,
}

impl RpcWindowClient {
    pub(crate) async fn connect(callback_socket: &Path) -> Result<Self, ConnectError> {
        let codec_builder = tokio_util::codec::LengthDelimitedCodec::builder();
        let conn = UnixStream::connect(callback_socket)
            .await
            .map_err(|source| ConnectError { path: callback_socket.to_path_buf(), source })?;
        let transport =
            serde_transport::new(codec_builder.new_framed(conn), MessagePack::default());
        let client = KeydoClientClient::new(client::Config::default(), transport).spawn();
        Ok(Self { client, last_buffer: None })
    }

    /// What to send for `buffer`: the cells changed since the last frame, or all of them.
    fn payload(&mut self, buffer: Buffer) -> RenderPayload {
        let payload = match self.last_buffer.as_ref() {
            Some(previous) if previous.area == buffer.area => {
                let updates = previous
                    .diff(&buffer)
                    .into_iter()
                    .map(|(x, y, cell)| BufferCellUpdate { x, y, cell: cell.clone() })
                    .collect();
                RenderPayload::Diff { area: buffer.area, updates }
            }
            _ => RenderPayload::Full { buffer: buffer.clone() },
        };
        self.last_buffer = Some(buffer);
        payload
    }
}

fn wire_cursor(cursor: CursorRenderInfo) -> Cursor {
    let PrimaryCursor { position: (x, y), style, blink, .. } = cursor.primary;
    let shape = match style {
        CursorStyle::Block => CursorShape::Block,
        CursorStyle::Underline => CursorShape::Underline,
        CursorStyle::Bar => CursorShape::Bar,
    };
    Cursor { x, y, shape, blink }
}

// The engine names the operation that failed, so these return tarpc's error as it is.
impl WindowClient for RpcWindowClient {
    fn render(&mut self, frame: Frame) -> ClientFuture<'_> {
        let Frame { cells: buffer, cursor, .. } = frame;
        let render =
            RenderResult { payload: self.payload(buffer), cursor: cursor.map(wire_cursor) };
        Box::pin(async move { Ok(self.client.render(context::current(), render).await?) })
    }

    fn exit(&mut self) -> ClientFuture<'_> {
        Box::pin(async move { Ok(self.client.exit(context::current()).await?) })
    }

    fn write_terminal(&mut self, bytes: Vec<u8>) -> ClientFuture<'_> {
        Box::pin(async move { Ok(self.client.write_terminal(context::current(), bytes).await?) })
    }
}

#[cfg(test)]
mod tests;
