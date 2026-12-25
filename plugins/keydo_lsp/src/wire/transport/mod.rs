//! The language server base protocol: `Content-Length`-framed JSON over a pair of pipes.

use keydo_stdx::error::with_causes;
use snafu::ResultExt;
use snafu::Snafu;
use tokio::io::AsyncBufReadExt;
use tokio::io::AsyncRead;
use tokio::io::AsyncReadExt;
use tokio::io::AsyncWrite;
use tokio::io::AsyncWriteExt;
use tokio::io::BufReader;
use tokio::sync::mpsc;

use crate::wire::jsonrpc::Message;

/// The largest body this client will read.
const MAX_CONTENT_LENGTH: usize = 128 * 1024 * 1024;

/// The longest a single header line may be.
const MAX_HEADER_LINE: usize = 8 * 1024;

/// Why a message could not be read or written. `Read` and `Write` name the operation; the others
/// are conditions of what the server sent, which the reader reports as a failed read.
#[derive(Debug, Snafu)]
pub enum TransportError {
    #[snafu(display("Could not read from the language server"))]
    Read { source: std::io::Error },

    #[snafu(display("Could not write to the language server"))]
    Write { source: std::io::Error },

    #[snafu(display("A header line is not valid UTF-8"))]
    HeaderEncoding { source: std::string::FromUtf8Error },

    #[snafu(display("Content-Length {value:?} is not a length"))]
    MalformedContentLength { value: String },

    #[snafu(display("A header line ran past the {MAX_HEADER_LINE} byte limit"))]
    HeaderTooLong,

    #[snafu(display("Content-Length {length} exceeds the {MAX_CONTENT_LENGTH} byte limit"))]
    ContentTooLarge { length: usize },

    #[snafu(display("A message body is not valid JSON-RPC"))]
    Body { source: serde_json::Error },
}

/// One server connection; dropping the sender closes the writer.
pub struct Transport {
    pub outgoing: mpsc::UnboundedSender<Message>,
    pub incoming: mpsc::UnboundedReceiver<Message>,
}

pub fn spawn<R, W>(reader: R, mut writer: W) -> Transport
where
    R: AsyncRead + Unpin + Send + 'static,
    W: AsyncWrite + Unpin + Send + 'static,
{
    let (incoming_tx, incoming) = mpsc::unbounded_channel();
    let (outgoing, mut outgoing_rx) = mpsc::unbounded_channel();

    tokio::spawn(async move {
        let mut reader = BufReader::new(reader);
        loop {
            match read_message(&mut reader).await {
                Ok(Some(message)) => {
                    if incoming_tx.send(message).is_err() {
                        return;
                    }
                }
                Ok(None) => return,
                // The frame said where this message ends, so the next one is still readable.
                Err(err @ TransportError::Body { .. }) => {
                    tracing::warn!("Skipping a message from the server: {}", with_causes(&err));
                }
                Err(err) => {
                    let causes = with_causes(&err);
                    match err {
                        TransportError::Read { .. } => tracing::error!("{causes}"),
                        _ => tracing::error!("Could not read from the language server: {causes}"),
                    }
                    return;
                }
            }
        }
    });

    tokio::spawn(async move {
        while let Some(message) = outgoing_rx.recv().await {
            if let Err(err) = write_message(&mut writer, &message).await {
                // `Write` names the operation, and the others cannot come from a write.
                tracing::error!("{}", with_causes(&err));
                return;
            }
        }
    });

    Transport { outgoing, incoming }
}

/// Reads one framed message, or `None` at a clean end of stream.
async fn read_message<R>(reader: &mut BufReader<R>) -> Result<Option<Message>, TransportError>
where
    R: AsyncRead + Unpin,
{
    let mut content_length = None;
    let length = loop {
        let mut line = Vec::new();
        let read = reader
            .take(MAX_HEADER_LINE as u64)
            .read_until(b'\n', &mut line)
            .await
            .context(ReadSnafu)?;
        if read == 0 {
            return Ok(None);
        }
        if read == MAX_HEADER_LINE && !line.ends_with(b"\n") {
            return HeaderTooLongSnafu.fail();
        }
        let line = String::from_utf8(line).context(HeaderEncodingSnafu)?;
        let line = line.trim_end_matches(['\r', '\n']);
        if line.is_empty() {
            match content_length {
                Some(length) => break length,
                // A header block that named no length was never a message.
                None => continue,
            }
        }
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        if name.trim().eq_ignore_ascii_case("content-length") {
            let value = value.trim();
            let length = value
                .parse::<usize>()
                .map_err(|_| TransportError::MalformedContentLength { value: value.to_string() })?;
            if length > MAX_CONTENT_LENGTH {
                return Err(TransportError::ContentTooLarge { length });
            }
            content_length = Some(length);
        }
    };

    let mut body = vec![0; length];
    reader.read_exact(&mut body).await.context(ReadSnafu)?;
    serde_json::from_slice(&body).map(Some).context(BodySnafu)
}

async fn write_message<W>(writer: &mut W, message: &Message) -> Result<(), TransportError>
where
    W: AsyncWrite + Unpin,
{
    let body = serde_json::to_vec(message).context(BodySnafu)?;
    let header = format!("Content-Length: {}\r\n\r\n", body.len());
    writer.write_all(header.as_bytes()).await.context(WriteSnafu)?;
    writer.write_all(&body).await.context(WriteSnafu)?;
    writer.flush().await.context(WriteSnafu)?;
    Ok(())
}

/// Drains a server's stderr into the log; a full pipe would block the server.
pub fn drain_stderr<R>(name: String, stderr: R)
where
    R: AsyncRead + Unpin + Send + 'static,
{
    tokio::spawn(async move {
        let mut reader = BufReader::new(stderr);
        let mut line = Vec::new();
        loop {
            line.clear();
            // Read bytes, not text: one non-UTF-8 byte must not stop the draining and
            // leave the server blocked on a full pipe.
            match reader.read_until(b'\n', &mut line).await {
                Ok(0) | Err(_) => return,
                Ok(_) => {
                    let text = String::from_utf8_lossy(&line);
                    tracing::debug!(server = %name, "{}", text.trim_end());
                }
            }
        }
    });
}

#[cfg(test)]
mod tests;
