//! The language server base protocol: `Content-Length`-framed JSON over a pair of pipes.
//!
//! [`spawn`] is generic over the reader and writer rather than taking a child process, so the
//! framing can be exercised over an in-memory duplex with no subprocess involved.

use snafu::Snafu;
use tokio::io::AsyncBufReadExt;
use tokio::io::AsyncRead;
use tokio::io::AsyncReadExt;
use tokio::io::AsyncWrite;
use tokio::io::AsyncWriteExt;
use tokio::io::BufReader;
use tokio::sync::mpsc;

use crate::jsonrpc::Message;

/// Guards against a corrupt or hostile header wedging us on a huge allocation.
const MAX_CONTENT_LENGTH: usize = 128 * 1024 * 1024;

#[derive(Debug, Snafu)]
pub enum TransportError {
    #[snafu(display("Reading from the language server: {source}"))]
    Read { source: std::io::Error },

    #[snafu(display("Writing to the language server: {source}"))]
    Write { source: std::io::Error },

    #[snafu(display("Header line is not valid UTF-8: {source}"))]
    HeaderEncoding { source: std::string::FromUtf8Error },

    #[snafu(display("Content-Length {value:?} is not a length"))]
    MalformedContentLength { value: String },

    #[snafu(display("Content-Length {length} exceeds the {MAX_CONTENT_LENGTH} byte limit"))]
    ContentTooLarge { length: usize },

    #[snafu(display("Message body is not valid JSON-RPC: {source}"))]
    Body { source: serde_json::Error },
}

/// One server connection. Dropping the sender closes the writer; the receiver ends when the
/// server closes its output, which is how a crash surfaces.
pub struct Transport {
    pub outgoing: mpsc::UnboundedSender<Message>,
    pub incoming: mpsc::UnboundedReceiver<Message>,
}

pub fn spawn<R, W>(reader: R, writer: W) -> Transport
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
                        // Nobody is listening any more; this is the shutdown path.
                        return;
                    }
                }
                Ok(None) => return,
                // One message the client could not read. The frame boundary is known, so the
                // next one is still readable; giving up here would take down a session over a
                // notification nobody was waiting for.
                Err(TransportError::Body { source }) => {
                    tracing::warn!("skipping an unreadable message from the server: {source}");
                }
                Err(err) => {
                    tracing::error!("language server transport failed: {err}");
                    return;
                }
            }
        }
    });

    tokio::spawn(async move {
        let mut writer = writer;
        while let Some(message) = outgoing_rx.recv().await {
            if let Err(err) = write_message(&mut writer, &message).await {
                tracing::error!("writing to language server: {err}");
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
        // Headers are ASCII and `\r\n` terminated, but a server that dies mid-header would
        // hand us a partial line, so read bytes and validate rather than assuming UTF-8.
        let mut line = Vec::new();
        let read = reader
            .read_until(b'\n', &mut line)
            .await
            .map_err(|source| TransportError::Read { source })?;
        if read == 0 {
            return Ok(None);
        }
        let line =
            String::from_utf8(line).map_err(|source| TransportError::HeaderEncoding { source })?;
        let line = line.trim_end_matches(['\r', '\n']);
        if line.is_empty() {
            match content_length {
                Some(length) => break length,
                // A blank line with no length before it ends a header block that was never a
                // message: a wrapper script echoing a newline, or one printing a line of its
                // own first. Nothing of a real message has been consumed, so the headers
                // start again on the next line rather than the session ending here.
                None => continue,
            }
        }
        let Some((name, value)) = line.split_once(':') else {
            // The spec defines only Content-Length and Content-Type; anything unrecognised
            // is ignored rather than fatal.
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
    reader.read_exact(&mut body).await.map_err(|source| TransportError::Read { source })?;
    // The framing already said where this message ends, so one the client cannot make sense of
    // costs that message and not the connection. `Ok(None)` here would mean end of stream, so
    // an undecodable body is reported as itself and the caller reads on.
    match serde_json::from_slice(&body) {
        Ok(message) => Ok(Some(message)),
        Err(source) => Err(TransportError::Body { source }),
    }
}

async fn write_message<W>(writer: &mut W, message: &Message) -> Result<(), TransportError>
where
    W: AsyncWrite + Unpin,
{
    let body = serde_json::to_vec(message).map_err(|source| TransportError::Body { source })?;
    let header = format!("Content-Length: {}\r\n\r\n", body.len());
    writer.write_all(header.as_bytes()).await.map_err(|source| TransportError::Write { source })?;
    writer.write_all(&body).await.map_err(|source| TransportError::Write { source })?;
    writer.flush().await.map_err(|source| TransportError::Write { source })?;
    Ok(())
}

/// Drains a server's stderr into the log. Servers use it for their own diagnostics, and a
/// full pipe would block them.
pub fn drain_stderr<R>(name: String, stderr: R)
where
    R: AsyncRead + Unpin + Send + 'static,
{
    tokio::spawn(async move {
        let mut lines = BufReader::new(stderr).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            tracing::debug!(server = %name, "{line}");
        }
    });
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use tokio::io::AsyncWriteExt;

    use super::*;
    use crate::jsonrpc::RequestId;

    fn framed(body: &str) -> Vec<u8> {
        format!("Content-Length: {}\r\n\r\n{body}", body.len()).into_bytes()
    }

    async fn decode(bytes: &[u8]) -> Result<Option<Message>, TransportError> {
        let mut reader = BufReader::new(bytes);
        read_message(&mut reader).await
    }

    #[tokio::test]
    async fn reads_a_framed_message() {
        let bytes = framed(r#"{"jsonrpc":"2.0","id":1,"result":{"ok":true}}"#);
        let message = decode(&bytes).await.expect("read").expect("a message");
        assert_eq!(
            message,
            Message::Response { id: RequestId::Number(1), result: Ok(json!({"ok": true})) }
        );
    }

    #[tokio::test]
    async fn ignores_content_type_and_accepts_any_header_case() {
        let body = r#"{"jsonrpc":"2.0","method":"initialized","params":{}}"#;
        let bytes = format!(
            "content-length: {}\r\nContent-Type: application/vscode-jsonrpc; charset=utf-8\r\n\r\n{body}",
            body.len()
        )
        .into_bytes();
        let message = decode(&bytes).await.expect("read").expect("a message");
        assert_eq!(message, Message::notification("initialized", json!({})));
    }

    #[tokio::test]
    async fn a_clean_end_of_stream_is_not_an_error() {
        assert!(decode(b"").await.expect("read").is_none());
    }

    /// The frame said where this message ends, so the next one is still readable. Reporting
    /// the body separately is what lets the reader carry on instead of dropping the session.
    #[tokio::test]
    async fn an_unreadable_body_is_reported_as_itself() {
        let bytes = framed("{not json at all");

        assert!(matches!(decode(&bytes).await, Err(TransportError::Body { .. })));
    }

    #[tokio::test]
    async fn a_message_after_an_unreadable_one_is_still_read() {
        let mut bytes = framed("{not json at all");
        bytes.extend(framed(r#"{"jsonrpc":"2.0","method":"after","params":{}}"#));
        let mut reader = BufReader::new(&bytes[..]);

        assert!(matches!(read_message(&mut reader).await, Err(TransportError::Body { .. })));
        let Ok(Some(Message::Notification { method, .. })) = read_message(&mut reader).await else {
            panic!("the next message should still be readable");
        };
        assert_eq!(method, "after");
    }

    /// A wrapper script echoing a newline before the server's own output should not take the
    /// connection down.
    #[tokio::test]
    async fn stray_blank_lines_before_the_headers_are_skipped() {
        let mut bytes = b"\r\n\r\n".to_vec();
        bytes.extend(framed(r#"{"jsonrpc":"2.0","method":"late","params":{}}"#));

        let Ok(Some(Message::Notification { method, .. })) = decode(&bytes).await else {
            panic!("expected the message after the noise");
        };
        assert_eq!(method, "late");
    }

    /// A wrapper that prints a line of its own — a debugger port, a version banner — ends a
    /// header block that never named a length. The message after it is still a message, and
    /// nothing of it has been consumed, so the session carries on.
    #[tokio::test]
    async fn a_stray_non_blank_line_before_the_headers_does_not_end_the_session() {
        let mut bytes = b"Debugger listening on ws://127.0.0.1:9229/abc\r\n\r\n".to_vec();
        bytes.extend(framed(r#"{"jsonrpc":"2.0","method":"late","params":{}}"#));

        let Ok(Some(Message::Notification { method, .. })) = decode(&bytes).await else {
            panic!("expected the message after the noise");
        };
        assert_eq!(method, "late");
    }

    /// A server that dies mid-header leaves a line with no terminator behind it. That is the
    /// end of the stream, not a message and not an error.
    #[tokio::test]
    async fn a_header_line_unterminated_at_eof_ends_the_stream() {
        assert!(decode(b"Content-Length: 12").await.expect("read").is_none());
    }

    /// The limit is a ceiling on what is accepted, not the first size refused.
    #[tokio::test]
    async fn a_content_length_at_the_limit_is_accepted() {
        let bytes = format!("Content-Length: {MAX_CONTENT_LENGTH}\r\n\r\n").into_bytes();

        // The body never arrives, so this fails on reading it rather than on its header.
        assert!(matches!(decode(&bytes).await, Err(TransportError::Read { .. })));
    }

    #[tokio::test]
    async fn an_absurd_content_length_is_refused_before_allocating() {
        let bytes = b"Content-Length: 999999999999\r\n\r\n".to_vec();
        assert!(matches!(decode(&bytes).await, Err(TransportError::ContentTooLarge { .. })));
    }

    #[tokio::test]
    async fn a_truncated_body_is_an_error_not_a_partial_message() {
        let mut bytes = framed(r#"{"jsonrpc":"2.0","id":1,"result":1}"#);
        bytes.truncate(bytes.len() - 5);
        assert!(matches!(decode(&bytes).await, Err(TransportError::Read { .. })));
    }

    #[tokio::test]
    async fn messages_round_trip_over_a_duplex() {
        // Both pumps against an in-memory pipe: what we write is what a server would read.
        let (ours, theirs) = tokio::io::duplex(4096);
        let (our_read, our_write) = tokio::io::split(ours);
        let (their_read, mut their_write) = tokio::io::split(theirs);

        let transport = spawn(our_read, our_write);
        transport
            .outgoing
            .send(Message::request(1, "initialize", json!({"processId": null})))
            .expect("send");

        // Read it back off the far end exactly as a server would.
        let mut server_side = BufReader::new(their_read);
        let seen = read_message(&mut server_side).await.expect("read").expect("a message");
        assert_eq!(seen, Message::request(1, "initialize", json!({"processId": null})));

        // And a reply travels the other way.
        let body = r#"{"jsonrpc":"2.0","id":1,"result":{"capabilities":{}}}"#;
        their_write.write_all(&framed(body)).await.expect("write");

        let mut incoming = transport.incoming;
        let reply = incoming.recv().await.expect("a reply");
        assert_eq!(
            reply,
            Message::Response { id: RequestId::Number(1), result: Ok(json!({"capabilities": {}})) }
        );
    }

    #[tokio::test]
    async fn several_messages_arrive_in_order() {
        let mut bytes = Vec::new();
        for i in 1..=3 {
            bytes.extend(framed(&format!(r#"{{"jsonrpc":"2.0","id":{i},"result":{i}}}"#)));
        }
        let mut reader = BufReader::new(&bytes[..]);
        for i in 1..=3 {
            let message = read_message(&mut reader).await.expect("read").expect("a message");
            assert_eq!(
                message,
                Message::Response { id: RequestId::Number(i), result: Ok(json!(i)) }
            );
        }
        assert!(read_message(&mut reader).await.expect("read").is_none());
    }
}
