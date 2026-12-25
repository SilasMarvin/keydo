use ropey::Rope;
use smallvec::smallvec;

use super::*;
use crate::buffer::core::Buffer;
use crate::config::EditorConfig;
use crate::tui::widget::document::text_annotation::InlineAnnotation;

/// Anchor + vertical offset for a height-10 viewport, scrolloff 2,
/// no soft wrap.
fn aligned(doc: &Rope, cursor_line: usize, align: ViewAlign) -> (usize, usize) {
    let slice = doc.slice(..);
    anchor_for_aligned_cursor(
        slice,
        slice.line_to_char(cursor_line),
        10,
        align,
        2,
        &TextFormat::default(),
        &TextAnnotations::default(),
    )
}

#[test]
fn test_anchor_for_aligned_cursor() {
    let doc: Rope = (0..30).map(|i| format!("line {i}\n")).collect::<String>().into();
    let line = |i: usize| doc.slice(..).line_to_char(i);

    // Top/Bottom keep the cursor scrolloff rows inside the viewport;
    // Center puts it on row height / 2.
    assert_eq!(aligned(&doc, 15, ViewAlign::Top), (line(13), 0));
    assert_eq!(aligned(&doc, 15, ViewAlign::Center), (line(10), 0));
    assert_eq!(aligned(&doc, 15, ViewAlign::Bottom), (line(8), 0));

    // Near the start of the document the anchor saturates at line 0.
    assert_eq!(aligned(&doc, 3, ViewAlign::Center), (0, 0));

    // Near the end the anchor clamps so the view never scrolls past the
    // last line: max top row = 31 rows - 10 = 21.
    assert_eq!(aligned(&doc, 29, ViewAlign::Top), (line(21), 0));
}

#[test]
fn aligning_clamps_below_rows_of_inline_text_before_the_first_character() {
    // 12 columns of inline text before char 0, in an 11-wide view: line 0's own row is row 1,
    // so the document is one row taller than its lines.
    let doc: Rope = (0..30).map(|i| format!("line {i}\n")).collect::<String>().into();
    let slice = doc.slice(..);
    let inline = [InlineAnnotation { char_idx: 0, text: "@".repeat(12).into(), style: None }];
    let mut annotations = TextAnnotations::default();
    annotations.add_inline_annotations(&inline);
    let format = TextFormat { soft_wrap: true, viewport_width: 11, ..TextFormat::default() };

    let (anchor, offset) = anchor_for_aligned_cursor(
        slice,
        slice.line_to_char(29),
        10,
        ViewAlign::Top,
        2,
        &format,
        &annotations,
    );

    // 32 rows in all, so the last view starts on row 22, one below line 21's own row.
    let top_row = visual_offset_from_block(slice, 0, anchor, &format, &annotations).0.row + offset;
    assert_eq!(top_row, 22);
    assert_eq!(anchor, slice.line_to_char(21));
}

#[test]
fn test_anchor_for_aligned_cursor_short_doc() {
    // A document shorter than the viewport never scrolls.
    let doc = Rope::from("one\ntwo\nthree\n");
    assert_eq!(aligned(&doc, 2, ViewAlign::Center), (0, 0));
    assert_eq!(aligned(&doc, 2, ViewAlign::Bottom), (0, 0));
}

fn doc_with_buffer(text: &str, selection: Selection) -> Document {
    let buffer = Buffer::builder()
        .from_rope("clamp-test", Rope::from_str(text))
        .build()
        .expect("memory buffer build");
    let buffer = SharedBuffer::new(buffer);
    let mut doc = Document::new(buffer);
    doc.selection = selection;
    doc
}

const AREA: Rect = Rect::new(0, 0, 20, 10);

/// Runs `read` with the view of a window on the default config.
fn viewing<R>(read: impl FnOnce(Ctx<'_, InWindow>) -> R) -> R {
    crate::test::engine::viewing(EditorConfig::default(), read)
}

#[test]
fn a_document_nobody_settles_is_laid_out_the_same_every_time() {
    let text: String = (0..100).map(|i| format!("line {i}\n")).collect();
    let mut doc = doc_with_buffer(&text, Selection::point(0));
    doc.selection = Selection::point(doc.buffer.read().rope.line_to_char(50));
    doc.align_view(ViewAlign::Center);
    let cells: Vec<_> =
        viewing(|view| (0..2).map(|_| doc.laid(AREA, None, view).cursor_cell()).collect());

    assert_eq!(cells, [Some((0, 5).into()); 2], "centred, both times");
    assert_eq!(doc.saved_view(), ViewPosition::default(), "and nothing was saved");
}

#[test]
fn settling_saves_the_view_and_spends_the_alignment() {
    let text: String = (0..100).map(|i| format!("line {i}\n")).collect();
    let mut doc = doc_with_buffer(&text, Selection::point(0));
    doc.selection = Selection::point(doc.buffer.read().rope.line_to_char(50));
    doc.align_view(ViewAlign::Center);
    let laid_out = viewing(|view| doc.laid(AREA, None, view).view());

    viewing(|view| doc.settle_view(AREA, None, view));

    assert_eq!(doc.saved_view(), laid_out);
    assert_eq!(doc.align, None);
    let again = viewing(|view| doc.laid(AREA, None, view).view());
    assert_eq!(again, laid_out, "a settled view is laid out where it is");
}

#[test]
fn two_moves_settled_once_can_end_elsewhere_than_settled_after_each() {
    let text: String = (0..100).map(|i| format!("line {i}\n")).collect();
    let view_after = |settle_between: bool| {
        let mut doc = doc_with_buffer(&text, Selection::point(0));
        let buffer = doc.buffer.clone();
        let line = |line| Selection::point(buffer.read().rope.line_to_char(line));
        doc.selection = line(60);
        if settle_between {
            viewing(|view| doc.settle_view(AREA, None, view));
        }
        doc.selection = line(56);
        viewing(|view| doc.settle_view(AREA, None, view));
        doc.saved_view()
    };

    // Line 56 is in the view line 60 scrolled to, and below the one the document opened at.
    assert_ne!(view_after(true), view_after(false));
}

#[test]
fn an_area_with_no_room_leaves_the_view_and_the_alignment_waiting() {
    let mut doc = doc_with_buffer("one\ntwo\n", Selection::point(4));
    doc.align_view(ViewAlign::Center);

    viewing(|view| doc.settle_view(Rect::new(0, 0, 20, 0), None, view));

    assert_eq!(doc.align, Some(ViewAlign::Center));
    assert_eq!(doc.saved_view(), ViewPosition::default());
}

#[test]
fn clamp_selection_shrinks_selection_past_doc_end() {
    let mut doc = doc_with_buffer("hello", Selection::point(50));
    doc.clamp_selection();
    assert_eq!(doc.selection.primary().head, 5);
    assert_eq!(doc.selection.primary().anchor, 5);
}

#[test]
fn clamp_selection_no_op_when_in_bounds() {
    let mut doc = doc_with_buffer(
        "hello world",
        Selection::new(smallvec![crate::selection::Range::new(2, 4)], 0),
    );
    doc.clamp_selection();
    assert_eq!(doc.selection.primary().head, 4);
    assert_eq!(doc.selection.primary().anchor, 2);
}

#[test]
fn clamp_selection_reflects_subsequent_buffer_shrink() {
    // Simulate a refresh: shrink the buffer in place, then clamp.
    let mut doc = doc_with_buffer("hello world", Selection::point(11));
    doc.clamp_selection();
    assert_eq!(doc.selection.primary().head, 11);

    {
        let mut guard = doc.buffer.write();
        guard.rope = Rope::from_str("hi");
    }
    doc.clamp_selection();
    assert_eq!(doc.selection.primary().head, 2);
    assert_eq!(doc.selection.primary().anchor, 2);
}

#[test]
fn a_selection_past_the_end_after_a_reload_is_clamped_then_followed() {
    let mut doc = doc_with_buffer("hello world", Selection::point(10));
    doc.view.anchor = 10;
    let reloaded = Rope::from_str("hi\n");
    doc.buffer.write().rope = reloaded.clone();
    let insert =
        crate::transaction::Transaction::change(&reloaded, [(0, 0, Some("x".into()))].into_iter());

    doc.follow(insert.changes());

    assert_eq!(doc.selection.primary(), Range::point(4));
    assert_eq!(doc.view.anchor, 4);
}

#[test]
fn clamp_selection_handles_multi_range_selection() {
    let ranges = smallvec![
        crate::selection::Range::new(0, 2),
        crate::selection::Range::new(8, 12),
        crate::selection::Range::new(50, 60),
    ];
    let sel = Selection::new(ranges, 0);
    let mut doc = doc_with_buffer("hello", sel);
    doc.clamp_selection();
    let clamped: Vec<_> = doc.selection.ranges().to_vec();
    // Duplicate zero-width ranges at the clamped end collapse into one.
    assert_eq!(clamped.len(), 2);
    assert_eq!(clamped[0], crate::selection::Range::new(0, 2));
    assert_eq!(clamped[1].head, 5);
    assert_eq!(clamped[1].anchor, 5);
}

#[test]
fn clamp_selection_preserves_adjacent_ranges() {
    // Non-zero-width ranges that share an edge do not overlap per
    // `Range`'s contract and must be preserved by the clamp+normalize
    // pipeline.
    let ranges = smallvec![
        crate::selection::Range::new(0, 1),
        crate::selection::Range::new(2, 3),
        crate::selection::Range::new(3, 4),
    ];
    let sel = Selection::new(ranges, 0);
    let mut doc = doc_with_buffer("hello", sel);
    doc.clamp_selection();
    let clamped: Vec<_> = doc.selection.ranges().to_vec();
    assert_eq!(clamped.len(), 3);
    assert_eq!(clamped[0], crate::selection::Range::new(0, 1));
    assert_eq!(clamped[1], crate::selection::Range::new(2, 3));
    assert_eq!(clamped[2], crate::selection::Range::new(3, 4));
}

#[test]
fn clamp_selection_realigns_mid_grapheme_cursor() {
    // A cursor clamped to a position inside a multi-codepoint grapheme
    // must snap to the grapheme boundary via `ensure_invariants`.
    // 'é' here is 'e' + U+0301 (combining acute), two chars / one grapheme.
    let mut doc = doc_with_buffer("e\u{0301}!", Selection::point(1));
    doc.clamp_selection();
    let head = doc.selection.primary().head;
    assert!(head == 0 || head == 2, "expected grapheme boundary, got {head}");
}

#[test]
fn cursor_location_reports_coords_and_the_last_content_line() {
    // Char 6 is the `o` of `two`; the trailing newline leaves a fourth,
    // empty line that is not content.
    let location = doc_with_buffer("one\ntwo\nthree\n", Selection::point(6)).cursor_location();
    assert_eq!(location.coords, Position::new(1, 2));
    assert_eq!(location.last_content_line, 2);

    // A single-line document is its own last line.
    let single = doc_with_buffer("one", Selection::point(0)).cursor_location();
    assert_eq!(single.last_content_line, 0);
}
