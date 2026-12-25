use std::collections::VecDeque;
use std::pin::Pin;
use std::task::Context;
use std::task::Poll;

use serde_json::json;
use tokio::io::AsyncWriteExt;
use tokio::io::ReadBuf;

use super::*;
use crate::wire::jsonrpc::RequestId;

fn framed(body: &str) -> Vec<u8> {
    format!("Content-Length: {}\r\n\r\n{body}", body.len()).into_bytes()
}

async fn decode(bytes: &[u8]) -> Result<Option<Message>, TransportError> {
    let mut reader = BufReader::new(bytes);
    read_message(&mut reader).await
}

/// Hands back one chunk per read, the way a pipe delivers a message in pieces.
struct Chunks(VecDeque<Vec<u8>>);

impl AsyncRead for Chunks {
    fn poll_read(
        mut self: Pin<&mut Self>,
        _cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        if let Some(chunk) = self.0.pop_front() {
            let taken = chunk.len().min(buf.remaining());
            buf.put_slice(&chunk[..taken]);
            if taken < chunk.len() {
                self.0.push_front(chunk[taken..].to_vec());
            }
        }
        Poll::Ready(Ok(()))
    }
}

async fn decode_chunks(chunks: &[&[u8]]) -> Result<Option<Message>, TransportError> {
    let chunks = chunks.iter().map(|chunk| chunk.to_vec()).collect();
    let mut reader = BufReader::new(Chunks(chunks));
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

#[tokio::test]
async fn a_stray_non_blank_line_before_the_headers_does_not_end_the_session() {
    let mut bytes = b"Debugger listening on ws://127.0.0.1:9229/abc\r\n\r\n".to_vec();
    bytes.extend(framed(r#"{"jsonrpc":"2.0","method":"late","params":{}}"#));

    let Ok(Some(Message::Notification { method, .. })) = decode(&bytes).await else {
        panic!("expected the message after the noise");
    };
    assert_eq!(method, "late");
}

#[tokio::test]
async fn a_body_arriving_after_its_header_is_still_read() {
    let body = r#"{"jsonrpc":"2.0","method":"piecemeal","params":{}}"#;
    let header = format!("Content-Length: {}\r\n\r\n", body.len());
    let (first, second) = body.as_bytes().split_at(10);

    let message =
        decode_chunks(&[header.as_bytes(), first, second]).await.expect("read").expect("a message");

    assert_eq!(message, Message::notification("piecemeal", json!({})));
}

#[tokio::test]
async fn a_header_line_split_between_two_reads_is_rejoined() {
    let body = r#"{"jsonrpc":"2.0","method":"halved","params":{}}"#;
    let header = format!("Content-Length: {}\r\n\r\n", body.len());
    let (first, second) = header.as_bytes().split_at("Content-L".len());

    let message =
        decode_chunks(&[first, second, body.as_bytes()]).await.expect("read").expect("a message");

    assert_eq!(message, Message::notification("halved", json!({})));
}

#[tokio::test]
async fn a_header_line_past_the_limit_is_refused_rather_than_buffered() {
    let mut bytes = vec![b'X'; MAX_HEADER_LINE + 1];
    bytes.extend(b"\r\n\r\n");

    assert!(matches!(decode(&bytes).await, Err(TransportError::HeaderTooLong)));
}

#[tokio::test]
async fn a_written_message_is_framed_with_carriage_returns() {
    let mut written = Vec::new();

    write_message(&mut written, &Message::notification("exit", json!(null))).await.expect("write");

    assert_eq!(
        String::from_utf8(written).expect("the frame is text"),
        concat!("Content-Length: 33\r\n\r\n", r#"{"jsonrpc":"2.0","method":"exit"}"#)
    );
}

#[tokio::test]
async fn a_header_line_unterminated_at_eof_ends_the_stream() {
    assert!(decode(b"Content-Length: 12").await.expect("read").is_none());
}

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
    let (ours, theirs) = tokio::io::duplex(4096);
    let (our_read, our_write) = tokio::io::split(ours);
    let (their_read, mut their_write) = tokio::io::split(theirs);

    let transport = spawn(our_read, our_write);
    transport
        .outgoing
        .send(Message::request(1, "initialize", json!({"processId": null})))
        .expect("send");

    let mut server_side = BufReader::new(their_read);
    let seen = read_message(&mut server_side).await.expect("read").expect("a message");
    assert_eq!(seen, Message::request(1, "initialize", json!({"processId": null})));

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
        assert_eq!(message, Message::Response { id: RequestId::Number(i), result: Ok(json!(i)) });
    }
    assert!(read_message(&mut reader).await.expect("read").is_none());
}
