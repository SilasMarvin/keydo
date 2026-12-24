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
