use keydo_core::extensions::Extensions;
use keydo_core::mark::store::MarkStore;
use keydo_types::WindowId;
use ropey::Rope;

use super::*;
use crate::diagnostic::Reporter;
use crate::servers::status::ServerKey;

fn span(text: &str, start: usize, end: usize) -> std::ops::Range<usize> {
    let rope = Rope::from_str(text);
    displayed_span(rope.slice(..), Range { start, end })
}

#[test]
fn a_range_with_width_is_drawn_as_given() {
    assert_eq!(span("let x = 1;", 4, 5), 4..5);
}

#[test]
fn a_point_after_a_word_covers_that_word() {
    assert_eq!(span("ZZZpub mod action;", 6, 6), 0..6);
}

#[test]
fn a_point_at_a_word_boundary_prefers_the_word_it_starts() {
    assert_eq!(span("alpha beta", 6, 6), 6..10);
}

#[test]
fn a_point_past_trailing_whitespace_reaches_back_to_the_word() {
    assert_eq!(span("fn main   ", 10, 10), 3..7);
}

#[test]
fn a_point_with_no_word_behind_it_falls_back_to_one_char() {
    assert_eq!(span("{{{", 2, 2), 2..3);
}

#[test]
fn a_point_at_the_start_of_a_line_never_reaches_onto_the_line_above() {
    // A word ends the line above, so reaching back at all would reach it.
    let text = "let x = 1\n:Foo\n";
    let point = text.find('\n').expect("the line break") + 1;
    assert_eq!(span(text, point, point), point..point + 1, "the colon itself, nothing above");
}

#[test]
fn a_point_on_an_empty_line_draws_nothing_from_the_line_above() {
    let text = "let x = 1\n\nlet y = 2\n";
    let empty = 10;
    assert_eq!(span(text, empty, empty), empty..empty + 1);
}

#[test]
fn a_point_at_the_end_of_an_empty_document_draws_nothing_out_of_bounds() {
    let rope = Rope::from_str("");
    assert_eq!(displayed_span(rope.slice(..), Range { start: 0, end: 0 }), 0..0);
}

#[test]
fn a_range_past_the_end_is_clamped() {
    assert_eq!(span("abc", 1, 99), 1..3);
}

#[test]
fn a_point_at_the_end_of_the_document_is_drawn_on_the_character_behind_it() {
    let text = Rope::from_str("fn main() {\n");
    let end = text.len_chars();

    let span = displayed_span(text.slice(..), Range { start: end, end });

    assert!(!span.is_empty(), "a diagnostic the user can see");
    assert_eq!(span, (end - 1)..end);
}

#[test]
fn the_last_line_reaches_past_the_end_so_a_point_there_still_counts() {
    let rope = Rope::from_str("fn main() {");
    let end = rope.len_chars();
    let mut marks = MarkStore::default();
    marks.get_mut::<Diagnostics>().insert(
        Range { start: end, end },
        Diagnostic {
            severity: Severity::Error,
            message: "expected `}`".into(),
            reporter: Reporter::pushed_by(ServerKey {
                name: "test-server".into(),
                root: std::path::PathBuf::from("/project"),
            }),
            origin: None,
            unnecessary: false,
            deprecated: false,
        },
    );
    let extensions = Extensions::default();
    let doc = DocumentView::for_test(rope.slice(..), &marks, &extensions, 0, WindowId::new(1));

    let line = line_chars(rope.slice(..), 0).expect("the only line");

    assert!(line.end > end, "a point at {end} is on this line");
    assert_eq!(worst_on_line(doc, 0), Some(Severity::Error), "and its sign is drawn");
}

mod layout;
