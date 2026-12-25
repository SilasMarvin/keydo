use std::sync::Arc;

use keydo_core::buffer::core::Buffer as TextBuffer;
use keydo_core::config::EditorConfig;
use keydo_core::test::engine;
use keydo_core::test::engine::NoopDispatchSink;
use keydo_core::test::engine::Stage;
use ratatui::layout::Rect;

use super::*;

/// A client whose server end is gone, which is enough to diff frames against.
fn unconnected() -> RpcWindowClient {
    let (transport, _server) = tarpc::transport::channel::unbounded();
    let client = KeydoClientClient::new(client::Config::default(), transport).spawn();
    RpcWindowClient { client, last_buffer: None }
}

fn filled(width: u16, symbol: &str) -> Buffer {
    let mut buffer = Buffer::empty(Rect::new(0, 0, width, 1));
    for x in 0..width {
        buffer[(x, 0)].set_symbol(symbol);
    }
    buffer
}

#[tokio::test]
async fn the_first_frame_is_sent_whole_and_the_next_as_the_cells_that_changed() {
    let mut client = unconnected();

    let first = client.payload(filled(3, "a"));
    let mut changed = filled(3, "a");
    changed[(1, 0)].set_symbol("b");
    let second = client.payload(changed);

    assert!(matches!(first, RenderPayload::Full { .. }));
    let RenderPayload::Diff { updates, .. } = second else { panic!("a diff: {second:?}") };
    assert_eq!(updates.iter().map(|update| (update.x, update.y)).collect::<Vec<_>>(), [(1, 0)]);
}

#[tokio::test]
async fn a_frame_of_another_size_is_sent_whole() {
    let mut client = unconnected();

    client.payload(filled(3, "a"));
    let resized = client.payload(filled(4, "a"));

    assert!(matches!(resized, RenderPayload::Full { .. }));
}

#[test]
fn a_cursor_is_sent_where_it_is_and_as_it_looks() {
    let buffer = TextBuffer::builder().scratch("").build().expect("a buffer");
    let env = engine::env(EditorConfig::default());
    let mut stage = Stage::new(env, buffer, Arc::new(NoopDispatchSink));
    // Core alone can build a cursor, so change one it drew.
    let mut cursor = stage.draw_cells().1.expect("a cursor");
    for (style, shape, blink) in [
        (CursorStyle::Block, CursorShape::Block, false),
        (CursorStyle::Underline, CursorShape::Underline, true),
        (CursorStyle::Bar, CursorShape::Bar, false),
    ] {
        cursor.primary.position = (3, 7);
        cursor.primary.style = style;
        cursor.primary.blink = blink;

        assert_eq!(wire_cursor(cursor.clone()), Cursor { x: 3, y: 7, shape, blink });
    }
}
