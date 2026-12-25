use ropey::Rope;

use super::*;

#[test]
fn next_paragraph_selects_to_next_paragraph_start() {
    let rope = Rope::from("one\n\ntwo\n");
    let slice = rope.slice(..);

    let range = move_next_paragraph(slice, Range::point(0), 1, Movement::Move);
    // Selects "one\n\n" with the head at the start of "two".
    assert_eq!((range.anchor, range.head), (0, 5));

    // Clamps at the end of the document.
    let range = move_next_paragraph(slice, range, 5, Movement::Move);
    assert_eq!(range.head, slice.len_chars());
}

#[test]
fn prev_paragraph_moves_to_paragraph_start() {
    let rope = Rope::from("one\n\ntwo words\n");
    let slice = rope.slice(..);

    // Cursor on 'w' of "words".
    let range = move_prev_paragraph(slice, Range::point(9), 1, Movement::Move);
    assert_eq!(range.head, 5);

    // A second application crosses the blank line to the file start.
    let range = move_prev_paragraph(slice, range, 1, Movement::Move);
    assert_eq!(range.head, 0);
}
