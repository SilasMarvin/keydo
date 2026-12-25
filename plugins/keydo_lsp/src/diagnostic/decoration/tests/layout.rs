use keydo_core::config::EditorConfig;
use keydo_core::extensions::Extensions;
use keydo_core::mark::store::MarkStore;
use keydo_core::test::engine::providing;
use keydo_core::theme::ui;
use keydo_core::tui::widget::document::formatter::TextFormat;
use keydo_core::tui::widget::document::layout::RowAlign;
use keydo_types::WindowId;
use ropey::Rope;

use super::super::*;
use crate::diagnostic::Reporter;
use crate::servers::status::ServerKey;

const WINDOW: WindowId = WindowId::new(1);

fn diagnostic(severity: Severity, message: &str) -> Diagnostic {
    Diagnostic {
        severity,
        message: message.to_string(),
        reporter: Reporter::pushed_by(ServerKey {
            name: "test-server".into(),
            root: std::path::PathBuf::from("/project"),
        }),
        origin: None,
        unnecessary: false,
        deprecated: false,
    }
}

/// The rows a cursor at `cursor` is given, in a view `width` columns wide.
fn rows_at(text: &str, marked: &[(Range, Diagnostic)], cursor: usize, width: u16) -> Vec<String> {
    let rope = Rope::from_str(text);
    let mut marks = MarkStore::default();
    let tree = marks.get_mut::<Diagnostics>();
    for (range, diagnostic) in marked {
        tree.insert(*range, diagnostic.clone());
    }
    let extensions = Extensions::default();
    let doc = DocumentView::for_test(rope.slice(..), &marks, &extensions, cursor, WINDOW);
    let format = TextFormat { viewport_width: width, ..TextFormat::default() };
    let mut sink = LayoutSink::default();
    providing(EditorConfig::default(), |ctx| {
        DiagnosticLineLayout.layout(ctx, doc, &format, &mut sink);
    });
    sink.emitted_virtual_lines()
        .flat_map(|(_, _, lines)| lines.iter())
        .map(|line| {
            assert_eq!(line.align, RowAlign::View, "a message is about the text, not part of it");
            line.spans.iter().map(|(text, _)| text.as_str()).collect::<String>()
        })
        .collect()
}

#[test]
fn the_message_for_the_diagnostic_under_the_cursor_is_shown() {
    let marked = [(Range { start: 4, end: 5 }, diagnostic(Severity::Error, "unknown name"))];

    assert_eq!(rows_at("let x = 1;\n", &marked, 4, 40), ["unknown name"]);
}

#[test]
fn a_message_too_long_for_the_view_is_wrapped_onto_more_rows() {
    let message = "expected struct Duration, found struct Instant";
    let marked = [(Range { start: 4, end: 5 }, diagnostic(Severity::Error, message))];

    let rows = rows_at("let x = 1;\n", &marked, 4, 20);

    assert_eq!(rows, ["expected struct", "Duration, found", "struct Instant"]);
    assert!(rows.iter().all(|row| row.chars().count() <= 20), "every row fits the view");
}

#[test]
fn a_word_needs_room_for_the_space_before_it_to_stay_on_the_row() {
    // "abc" plus a space leaves seven columns of a ten-column view.
    let marked = |message| [(Range { start: 4, end: 5 }, diagnostic(Severity::Error, message))];

    assert_eq!(rows_at("let x = 1;\n", &marked("abc defghi"), 4, 10), ["abc defghi"]);
    assert_eq!(rows_at("let x = 1;\n", &marked("abc defghij"), 4, 10), ["abc", "defghij"]);
}

#[test]
fn a_word_longer_than_the_view_is_cut_rather_than_lost() {
    let message = "aaaaaaaaaaaaaaaaaaaaaaaa!";
    let marked = [(Range { start: 4, end: 5 }, diagnostic(Severity::Error, message))];

    assert_eq!(rows_at("let x = 1;\n", &marked, 4, 10), ["aaaaaaaaaa", "aaaaaaaaaa", "aaaa!"]);
}

#[test]
fn a_point_after_the_last_token_of_a_line_is_shown_only_on_that_line() {
    let text = "}\n\nfn f() {}\n";
    let marked = [(Range { start: 1, end: 1 }, diagnostic(Severity::Error, "expected R_CURLY"))];

    assert_eq!(rows_at(text, &marked, 1, 40), ["expected R_CURLY"]);
    assert!(rows_at(text, &marked, 2, 40).is_empty(), "the line below has no sign either");
}

#[test]
fn a_span_ending_where_the_cursors_line_starts_is_left_to_the_line_above() {
    let text = "let x = 1;\nlet y = 2;\n";
    let marked = [(Range { start: 0, end: 11 }, diagnostic(Severity::Warning, "unused"))];

    assert_eq!(rows_at(text, &marked, 10, 40), ["unused"]);
    assert!(rows_at(text, &marked, 11, 40).is_empty());
}

#[test]
fn a_point_at_the_start_of_the_cursors_line_is_shown() {
    let text = "let x = 1;\n:Foo\n";
    let marked = [(Range { start: 11, end: 11 }, diagnostic(Severity::Error, "stray colon"))];

    assert_eq!(rows_at(text, &marked, 11, 40), ["stray colon"]);
}

#[test]
fn the_worst_diagnostic_at_the_cursor_wins_the_row() {
    let marked = [
        (Range { start: 0, end: 9 }, diagnostic(Severity::Error, "the error")),
        (Range { start: 4, end: 7 }, diagnostic(Severity::Hint, "the hint")),
    ];

    assert_eq!(rows_at("let x = 1;\n", &marked, 5, 40), ["the error"]);
}

#[test]
fn a_warning_that_code_is_deprecated_is_underlined_and_struck_through() {
    let rope = Rope::from_str("old();\n");
    let mut marks = MarkStore::default();
    let deprecated = Diagnostic { deprecated: true, ..diagnostic(Severity::Warning, "use new()") };
    marks.get_mut::<Diagnostics>().insert(Range { start: 0, end: 3 }, deprecated);
    let mut sink = DecorationSink::default();
    let extensions = Extensions::default();
    let doc = DocumentView::for_test(rope.slice(..), &marks, &extensions, 0, WINDOW);
    let visible = Visible::for_test(0..1, None);

    let expected = providing(EditorConfig::default(), |ctx| {
        DiagnosticDecorationProvider.decorate(ctx, doc, &visible, &mut sink);
        [ui::DIAGNOSTIC_WARNING, ui::DIAGNOSTIC_DEPRECATED]
            .map(|key| ctx.runtime().theme().get(key))
    });

    let drawn: Vec<_> = sink.range_highlights().iter().map(|drawn| drawn.style).collect();
    assert_eq!(drawn, expected);
}

#[test]
fn squiggles_stack_in_the_order_the_protocol_numbers_the_severities() {
    let rope = Rope::from_str("let x = 1;\n");
    let mut marks = MarkStore::default();
    let tree = marks.get_mut::<Diagnostics>();
    tree.insert(Range { start: 0, end: 9 }, diagnostic(Severity::Error, "the error"));
    tree.insert(Range { start: 1, end: 8 }, diagnostic(Severity::Warning, "the warning"));
    tree.insert(Range { start: 2, end: 7 }, diagnostic(Severity::Information, "the info"));
    tree.insert(Range { start: 3, end: 6 }, diagnostic(Severity::Hint, "the hint"));
    let mut sink = DecorationSink::default();
    let extensions = Extensions::default();
    let doc = DocumentView::for_test(rope.slice(..), &marks, &extensions, 0, WINDOW);
    let visible = Visible::for_test(0..1, None);

    providing(EditorConfig::default(), |ctx| {
        DiagnosticDecorationProvider.decorate(ctx, doc, &visible, &mut sink);
    });

    let priority_of = |range: std::ops::Range<usize>| {
        sink.range_highlights()
            .iter()
            .find(|highlight| highlight.range == range)
            .unwrap_or_else(|| panic!("{range:?} is drawn"))
            .priority
    };
    // Severity 1 is the worst on the wire, so the lower number draws on top.
    assert!(priority_of(0..9) > priority_of(1..8), "an error sits over a warning");
    assert!(priority_of(1..8) > priority_of(2..7), "a warning sits over information");
    assert!(priority_of(2..7) > priority_of(3..6), "information sits over a hint");
}
