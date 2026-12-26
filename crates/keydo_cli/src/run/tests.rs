use keydo_server_common::BufferCellUpdate;
use ratatui::layout::Rect;

use super::*;

const BEGIN_SYNC: &str = "\x1b[?2026h";
const END_SYNC: &str = "\x1b[?2026l";
const HIDE: &str = "\x1b[?25l";
const SHOW: &str = "\x1b[?25h";
const STEADY_BLOCK: &str = "\x1b[2 q";
const CLEAR: &str = "\x1b[2J";

#[test]
fn a_workspace_keeps_its_server() {
    let root = Path::new("/home/someone/project");
    assert_eq!(server_id_for_workspace(root), server_id_for_workspace(root));
    assert_ne!(server_id_for_workspace(root), server_id_for_workspace(Path::new("/other")));
    // Sockets are named by this number, so a new kdc must still find a running server.
    assert_eq!(server_id_for_workspace(root), ServerId::new(11348433358100767857));
}

/// A screen `width` by `height` of `symbol`.
fn screen(width: u16, height: u16, symbol: &str) -> Buffer {
    let mut screen = Buffer::empty(Rect::new(0, 0, width, height));
    for cell in &mut screen.content {
        cell.set_symbol(symbol);
    }
    screen
}

fn full(width: u16, height: u16, symbol: &str) -> RenderPayload {
    RenderPayload::Full { buffer: screen(width, height, symbol) }
}

/// A diff that turns the first `cells` of a one-row screen into `b`.
fn diff(width: u16, cells: u16) -> RenderPayload {
    let cell = screen(1, 1, "b").content[0].clone();
    let updates = (0..cells).map(|x| BufferCellUpdate { x, y: 0, cell: cell.clone() });
    RenderPayload::Diff { area: Rect::new(0, 0, width, 1), updates: updates.collect() }
}

/// A terminal that keeps each write it is sent apart, once flushed.
#[derive(Default)]
struct Writes {
    sent: Vec<String>,
    unflushed: Vec<String>,
}

impl Write for Writes {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.unflushed.push(String::from_utf8(bytes.to_vec()).expect("text"));
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.sent.append(&mut self.unflushed);
        Ok(())
    }
}

/// What `draw` writes to a terminal `width` by `height`, with the cursor at `column`.
fn drawn(
    state: &mut ClientRenderState,
    (width, height): (u16, u16),
    payload: RenderPayload,
    column: Option<u16>,
) -> Vec<String> {
    let cursor = column.map(|x| Cursor { x, y: 0, style: CursorStyle::Block, blink: false });
    let mut out = Writes::default();
    draw(&mut out, state, Size { width, height }, RenderResult { payload, cursor }).expect("drawn");
    out.sent
}

#[test]
fn a_screen_from_before_a_resize_paints_what_fits() {
    let mut state = ClientRenderState::default();
    drawn(&mut state, (92, 4), full(92, 4, "a"), None);

    drawn(&mut state, (92, 4), full(229, 4, "b"), None);

    assert_eq!(state.shown.area, Rect::new(0, 0, 92, 4), "the terminal keeps its own size");
    assert_eq!(state.shown[(91, 3)].symbol(), "b");
}

#[test]
fn a_terminal_with_no_columns_paints_nothing() {
    let mut state = ClientRenderState::default();

    drawn(&mut state, (0, 4), full(10, 4, "d"), None);

    assert!(state.shown.content.is_empty());
}

#[test]
fn a_screen_smaller_than_the_terminal_leaves_the_rest_blank() {
    let mut state = ClientRenderState::default();

    drawn(&mut state, (10, 3), full(4, 2, "c"), None);

    assert_eq!(state.shown[(3, 1)].symbol(), "c");
    assert_eq!(state.shown[(9, 2)].symbol(), " ");
}

#[test]
fn a_resized_terminal_is_cleared_and_painted_whole() {
    let mut state = ClientRenderState::default();
    drawn(&mut state, (4, 1), full(4, 1, "a"), None);

    let same = drawn(&mut state, (4, 1), full(4, 1, "a"), None).concat();
    let wider = drawn(&mut state, (6, 1), full(6, 1, "a"), None).concat();

    assert!(!same.contains(CLEAR) && !same.contains('a'), "nothing changed: {same:?}");
    assert!(wider.find(CLEAR) < wider.find("aaaaaa"), "{wider:?}");
    assert!(wider.contains(CLEAR));
}

#[test]
fn the_cursor_is_shown_only_once_it_is_back_in_place() {
    let mut state = ClientRenderState::default();

    for (payload, cells) in [(full(9, 1, "a"), "aaaaaaaaa"), (diff(9, 4), "bbbb")] {
        let frame = drawn(&mut state, (9, 1), payload, Some(2)).concat();

        let at = |part: &str| frame.find(part).unwrap_or_else(|| panic!("{part:?}: {frame:?}"));
        let order = [at(HIDE), at(cells), at("\x1b[1;3H"), at(STEADY_BLOCK), at(SHOW)];
        assert!(order.is_sorted(), "{frame:?}");
        assert_eq!(frame.matches(SHOW).count(), 1, "{frame:?}");
    }
}

#[test]
fn a_frame_without_a_cursor_leaves_it_hidden() {
    let mut state = ClientRenderState::default();

    let frame = drawn(&mut state, (9, 1), full(9, 1, "a"), None).concat();

    assert!(frame.contains(HIDE) && !frame.contains(SHOW), "{frame:?}");
}

#[test]
fn a_frame_is_one_write_and_synchronized_only_if_it_takes_more_than_one_read() {
    let mut state = ClientRenderState::default();
    let width = 2 * u16::try_from(ONE_READ).expect("fits a row");
    drawn(&mut state, (width, 1), full(width, 1, "a"), None);

    for (cells, synced) in [(9, false), (width, true)] {
        let writes = drawn(&mut state, (width, 1), diff(width, cells), Some(2));
        drawn(&mut state, (width, 1), full(width, 1, "a"), None);

        assert_eq!(writes.len(), 1);
        assert_eq!(writes[0].len() > ONE_READ, synced);
        assert_eq!(writes[0].starts_with(BEGIN_SYNC), synced);
        assert_eq!(writes[0].ends_with(END_SYNC), synced);
    }
}

#[test]
fn a_resize_holds_the_screen_until_the_next_frame_or_terminal_write() {
    let mut state = ClientRenderState::default();
    drawn(&mut state, (9, 1), full(9, 1, "a"), None);

    let mut out = Writes::default();
    begin_sync(&mut out, &mut state).expect("begun");
    begin_sync(&mut out, &mut state).expect("still open");
    assert_eq!(out.sent.concat(), BEGIN_SYNC, "opened once");

    let frame = drawn(&mut state, (9, 1), diff(9, 1), None).concat();
    assert!(!frame.contains(BEGIN_SYNC) && frame.ends_with(END_SYNC), "{frame:?}");
    assert!(!state.sync_open, "the next resize opens another");

    begin_sync(&mut out, &mut state).expect("begun");
    out.sent.clear();
    write_terminal(&mut out, &mut state, b"bytes").expect("written");
    write_terminal(&mut out, &mut state, b"more").expect("written");
    assert_eq!(out.sent.concat(), format!("{END_SYNC}bytesmore"));
}

#[test]
fn a_diff_for_another_size_is_dropped() {
    let mut state = ClientRenderState::default();
    drawn(&mut state, (9, 1), full(9, 1, "a"), None);

    assert!(drawn(&mut state, (9, 1), diff(8, 3), Some(2)).is_empty());
    assert_eq!(state.shown, screen(9, 1, "a"));
}

#[tokio::test]
async fn a_server_that_goes_away_ends_the_client() {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("client.sock");
    let mut pushed = start_callback_server(&socket).unwrap();

    drop(UnixStream::connect(&socket).await.unwrap());

    assert!(matches!(pushed.recv().await, Some(ClientPush::Fatal(_))));
}
