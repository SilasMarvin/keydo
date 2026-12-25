use ratatui::backend::TestBackend;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;

use super::*;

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

#[test]
fn a_screen_from_before_a_resize_paints_what_fits() {
    let mut terminal = Terminal::new(TestBackend::new(92, 4)).expect("a terminal");
    terminal.draw(|frame| paint(frame.buffer_mut(), &screen(92, 4, "a"))).expect("drawn");

    terminal.draw(|frame| paint(frame.buffer_mut(), &screen(229, 4, "b"))).expect("drawn");

    let shown = terminal.backend().buffer();
    assert_eq!(shown.area, Rect::new(0, 0, 92, 4), "the terminal keeps its own size");
    assert_eq!(shown[(91, 3)].symbol(), "b");
}

#[test]
fn a_terminal_with_no_columns_paints_nothing() {
    let mut frame = Buffer::empty(Rect::new(0, 0, 0, 4));

    paint(&mut frame, &screen(10, 4, "d"));

    assert!(frame.content.is_empty());
}

#[test]
fn a_screen_smaller_than_the_terminal_leaves_the_rest_blank() {
    let mut terminal = Terminal::new(TestBackend::new(10, 3)).expect("a terminal");

    terminal.draw(|frame| paint(frame.buffer_mut(), &screen(4, 2, "c"))).expect("drawn");

    let shown = terminal.backend().buffer();
    assert_eq!(shown[(3, 1)].symbol(), "c");
    assert_eq!(shown[(9, 2)].symbol(), " ");
}
