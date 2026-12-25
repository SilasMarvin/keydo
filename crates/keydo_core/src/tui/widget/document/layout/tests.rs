use ropey::Rope;

use super::*;
use crate::position::visual_offset_from_block;
use crate::theme::ui;

fn text_format(soft_wrap: bool) -> TextFormat {
    TextFormat {
        soft_wrap,
        tab_width: 2,
        max_wrap: 3,
        max_indent_retain: 4,
        wrap_indicator: ".".into(),
        viewport_width: 17,
        soft_wrap_at_text_width: false,
    }
}

const PLAIN: StyleKey = ui::TEXT_MUTED;

/// A layout of `(anchor_doc_line, row_count)` blocks.
fn with_blocks(doc: RopeSlice, blocks: &[(usize, usize)], soft_wrap: bool) -> ViewLayout {
    let mut sink = LayoutSink::default();
    for &(anchor, rows) in blocks {
        let lines = (0..rows).map(|_| VirtualLine::text_aligned(vec![])).collect();
        sink.virtual_lines(anchor, lines, 0);
    }
    ViewLayout::lower(sink, doc, text_format(soft_wrap))
}

/// Row of `pos` in a walk that starts at the line holding `from`.
fn row_from(doc: RopeSlice, from: usize, pos: usize, layout: &ViewLayout) -> usize {
    visual_offset_from_block(doc, from, pos, layout.format(), &layout.annotations()).0.row
}

#[test]
fn reserved_rows_push_the_following_lines_down() {
    let rope = Rope::from_str("line0\nline1\nline2\n");
    let doc = rope.slice(..);

    let layout = with_blocks(doc, &[(1, 3)], false);

    assert_eq!(row_from(doc, 0, doc.line_to_char(1), &layout), 1, "the anchor line stays");
    assert_eq!(row_from(doc, 0, doc.line_to_char(2), &layout), 2 + 3);
}

#[test]
fn a_walk_starting_after_a_block_does_not_count_it_again() {
    let rope = Rope::from_str("line0\nline1\nline2\nline3\n");
    let doc = rope.slice(..);

    let layout = with_blocks(doc, &[(1, 2)], false);

    // The block after line 1 ends where line 2 starts. A walk from line 2 is past it.
    let line2 = doc.line_to_char(2);
    assert_eq!(row_from(doc, line2, doc.line_to_char(3), &layout), 1);
}

#[test]
fn a_wrapped_anchor_line_reserves_once_not_per_row() {
    let long = "aaaa bbbb cccc dddd eeee ffff gggg";
    let rope = Rope::from_str(&format!("{long}\nafter\n"));
    let doc = rope.slice(..);
    let plain = with_blocks(doc, &[], true);
    let wrapped_rows = row_from(doc, 0, doc.line_to_char(1), &plain);
    assert!(wrapped_rows >= 2, "the anchor line has to wrap for this to test anything");

    let layout = with_blocks(doc, &[(0, 2)], true);

    assert_eq!(row_from(doc, 0, doc.line_to_char(1), &layout), wrapped_rows + 2);
}

#[test]
fn a_block_after_the_last_line_is_not_reserved_before_it() {
    // Line 1 is the empty line after the trailing newline; it shares its end char with
    // line 0.
    let rope = Rope::from_str("line0\n");
    let doc = rope.slice(..);

    let layout = with_blocks(doc, &[(1, 2)], false);

    assert_eq!(row_from(doc, 0, doc.line_to_char(1), &layout), 1);
}

#[test]
fn a_last_line_without_a_line_ending_never_reserves_its_block() {
    // Exactly the view's width, so the end-of-text position wraps onto a row of its own.
    let rope = Rope::from_str(&"a".repeat(17));
    let doc = rope.slice(..);

    let layout = with_blocks(doc, &[(0, 2)], true);

    assert_eq!(row_from(doc, 0, doc.len_chars(), &layout), 1, "drawn after, never reserved");
}

#[test]
fn blocks_at_one_anchor_stack_in_the_order_they_were_emitted() {
    let rope = Rope::from_str("a\nb\n");
    let doc = rope.slice(..);
    let line = |text: &str| VirtualLine::text_aligned(vec![(text.into(), PLAIN)]);
    let mut sink = LayoutSink::default();
    sink.virtual_lines(0, vec![line("first")], 0);
    sink.virtual_lines(0, vec![line("second"), line("third")], 0);

    let layout = ViewLayout::lower(sink, doc, text_format(false));

    assert_eq!(row_from(doc, 0, doc.line_to_char(1), &layout), 1 + 3);
    let drawn: Vec<&str> =
        layout.virt[0].lines.iter().map(|line| line.spans[0].0.as_str()).collect();
    assert_eq!(drawn, ["first", "second", "third"]);
}

#[test]
fn blocks_at_one_anchor_stack_by_priority_before_emission_order() {
    let rope = Rope::from_str("a\nb\n");
    let doc = rope.slice(..);
    let line = |text: &str| VirtualLine::text_aligned(vec![(text.into(), PLAIN)]);
    let mut sink = LayoutSink::default();
    sink.virtual_lines(0, vec![line("late")], 10);
    sink.virtual_lines(0, vec![line("early")], -1);
    sink.virtual_lines(0, vec![line("also late")], 10);

    let layout = ViewLayout::lower(sink, doc, text_format(false));

    let drawn: Vec<&str> =
        layout.virt[0].lines.iter().map(|line| line.spans[0].0.as_str()).collect();
    assert_eq!(drawn, ["early", "late", "also late"]);
}

#[test]
fn inline_text_takes_room_in_the_line() {
    let rope = Rope::from_str("let a = run();\n");
    let doc = rope.slice(..);
    let mut sink = LayoutSink::default();
    sink.inline_text(5, ": u32", PLAIN);
    let layout = ViewLayout::lower(sink, doc, text_format(false));

    let col = visual_offset_from_block(doc, 0, 8, layout.format(), &layout.annotations()).0.col;

    assert_eq!(col, 8 + ": u32".len());
}

#[test]
fn inline_text_sharing_an_offset_keeps_its_emitted_order() {
    let rope = Rope::from_str("ab\n");
    let doc = rope.slice(..);
    let mut sink = LayoutSink::default();
    sink.inline_text(1, "x", PLAIN);
    sink.inline_text(0, "y", PLAIN);
    sink.inline_text(1, "z", PLAIN);

    let layout = ViewLayout::lower(sink, doc, text_format(false));

    let texts: Vec<&str> = layout.inline.iter().map(|a| a.text.as_str()).collect();
    assert_eq!(texts, ["y", "x", "z"]);
}

#[test]
fn inline_text_moved_to_a_grapheme_start_follows_what_was_already_there() {
    // Char 3 sits between the `\r` and the `\n`, and moves back to char 2.
    let rope = Rope::from_str("ab\r\ncd\n");
    let doc = rope.slice(..);
    let mut sink = LayoutSink::default();
    sink.inline_text(3, "x", PLAIN);
    sink.inline_text(2, "y", PLAIN);

    let layout = ViewLayout::lower(sink, doc, text_format(false));

    let texts: Vec<&str> = layout.inline.iter().map(|a| a.text.as_str()).collect();
    assert_eq!(texts, ["y", "x"]);
}

#[test]
fn line_endings_in_inline_text_are_drawn_as_spaces() {
    let rope = Rope::from_str("abc\ndef\n");
    let doc = rope.slice(..);
    let mut sink = LayoutSink::default();
    sink.inline_text(3, "x\ny\r\nz", PLAIN);

    let layout = ViewLayout::lower(sink, doc, text_format(false));

    assert_eq!(layout.inline[0].text.as_str(), "x y z");
    assert_eq!(row_from(doc, 0, doc.line_to_char(1), &layout), 1, "the line stays one row");
}

#[test]
fn inline_text_inside_a_grapheme_is_drawn_before_it() {
    // Char 3 sits between the `\r` and the `\n`.
    let rope = Rope::from_str("ab\r\ncdef\n");
    let doc = rope.slice(..);
    let mut sink = LayoutSink::default();
    sink.inline_text(3, "X", PLAIN);
    sink.inline_text(6, "YY", PLAIN);

    let layout = ViewLayout::lower(sink, doc, text_format(false));

    let col =
        |pos| visual_offset_from_block(doc, 0, pos, layout.format(), &layout.annotations()).0.col;
    assert_eq!(col(2), 1 + 2, "`X` is drawn before the line ending");
    assert_eq!(col(7), 2 + 3, "and the text after it is still laid out");
}

#[test]
fn inline_text_past_the_end_is_dropped() {
    let rope = Rope::from_str("ab\n");
    let doc = rope.slice(..);
    let mut sink = LayoutSink::default();
    sink.inline_text(100, "X", PLAIN);

    let layout = ViewLayout::lower(sink, doc, text_format(false));

    assert!(layout.inline.is_empty());
}
