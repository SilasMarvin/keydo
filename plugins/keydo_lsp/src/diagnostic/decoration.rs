//! Drawing diagnostics: squiggles, the message at the cursor, and signs in the margin.

use keydo_core::chars::word_at;
use keydo_core::context::Ctx;
use keydo_core::context::Global;
use keydo_core::plugin::deps::ratatui::style::Style;
use keydo_core::plugin::deps::ratatui::text::Span;
use keydo_core::tui::widget::document::decoration::DecorationProvider;
use keydo_core::tui::widget::document::decoration::DecorationSink;
use keydo_core::tui::widget::document::decoration::Visible;
use keydo_core::tui::widget::document::formatter::TextFormat;
use keydo_core::tui::widget::document::gutter::GutterItem;
use keydo_core::tui::widget::document::gutter::GutterLine;
use keydo_core::tui::widget::document::gutter::GutterLines;
use keydo_core::tui::widget::document::gutter::GutterRenderer;
use keydo_core::tui::widget::document::layout::LayoutProvider;
use keydo_core::tui::widget::document::layout::LayoutSink;
use keydo_core::tui::widget::document::layout::VirtualLine;
use keydo_core::tui::widget::document::provider::DocumentView;
use keydo_stdx::range::Range;
use ropey::RopeSlice;

use crate::diagnostic::Diagnostic;
use crate::diagnostic::Diagnostics;
use crate::diagnostic::Severity;

/// Above syntax and above line backgrounds.
const DIAGNOSTIC_PRIORITY: i32 = 200;

pub struct DiagnosticDecorationProvider;

impl DecorationProvider for DiagnosticDecorationProvider {
    fn enabled(&self, _: Ctx<'_, Global>, doc: DocumentView<'_>) -> bool {
        doc.marks.get::<Diagnostics>().is_some_and(|tree| !tree.is_empty())
    }

    fn decorate(
        &self,
        ctx: Ctx<'_, Global>,
        doc: DocumentView<'_>,
        visible: &Visible,
        sink: &mut DecorationSink,
    ) {
        let Some(tree) = doc.marks.get::<Diagnostics>() else {
            return;
        };

        // The mark query is half-open.
        let last_line = doc.text.len_lines().saturating_sub(1);
        let visible = Range {
            start: doc.text.line_to_char(visible.lines.start.min(last_line)),
            end: line_chars(doc.text, visible.lines.end.saturating_sub(1).min(last_line))
                .map_or(doc.text.len_chars() + 1, |line| line.end),
        };

        for (mark, diagnostic) in tree.overlapping_with(visible) {
            if !mark.is_valid() {
                continue;
            }
            for key in diagnostic.text_style_keys() {
                sink.range_highlight(
                    displayed_span(doc.text, mark.range),
                    ctx.runtime().theme().get(key),
                    // Worse severities sit on top, so an error's squiggle survives a hint drawn
                    // inside it. Equal severities fall back to emission order.
                    DIAGNOSTIC_PRIORITY - i32::from(u8::from(diagnostic.severity)),
                );
            }
        }
    }
}

/// The message for the diagnostic under the cursor, on a line of its own below it.
///
/// It takes room on screen, so it is a layout rather than a decoration: every movement measures
/// against it too. The cursor it reads is the one from before the movement, so the line follows
/// on the next frame.
pub struct DiagnosticLineLayout;

impl LayoutProvider for DiagnosticLineLayout {
    fn enabled(&self, _: Ctx<'_, Global>, doc: DocumentView<'_>) -> bool {
        doc.marks.get::<Diagnostics>().is_some_and(|tree| !tree.is_empty())
    }

    fn layout(
        &self,
        _: Ctx<'_, Global>,
        doc: DocumentView<'_>,
        format: &TextFormat,
        sink: &mut LayoutSink,
    ) {
        let Some(tree) = doc.marks.get::<Diagnostics>() else {
            return;
        };
        let cursor = doc.cursor.min(doc.text.len_chars());
        let line = doc.text.char_to_line(cursor);
        let Some(line_span) = line_chars(doc.text, line) else {
            return;
        };

        // Marks sharing a start come out in no set order, so the worst is kept by rank.
        let mut at_cursor: Option<((Severity, usize, String), &Diagnostic)> = None;
        // The same marks the gutter signs this line for.
        for (mark, diagnostic) in tree.overlapping_with(line_span) {
            if !mark.is_valid() {
                continue;
            }
            let span = displayed_span(doc.text, mark.range);
            // Count the closing edge: the cursor usually sits just past the token it is on.
            if !(span.start..=span.end).contains(&cursor) {
                continue;
            }
            // `displayed_span` clamps only the end, so a stale mark can come back inverted.
            let rank =
                (diagnostic.severity, span.end.saturating_sub(span.start), diagnostic.label());
            if at_cursor.as_ref().is_none_or(|(worst, _)| rank < *worst) {
                at_cursor = Some((rank, diagnostic));
            }
        }

        if let Some(((severity, ..), diagnostic)) = at_cursor {
            let style = severity.style_key();
            let rows = wrapped(&diagnostic.label(), format.viewport_width as usize)
                .into_iter()
                .map(|row| VirtualLine::view_aligned(vec![(row.into(), style)]))
                .collect();
            sink.virtual_lines(line, rows, DIAGNOSTIC_PRIORITY);
        }
    }
}

/// The message split into rows that fit the view, on word boundaries where it can.
///
/// A row is about the text rather than part of it, so it stays at the view's left edge and is
/// wrapped here; the host would draw one long row and cut it off at the edge.
fn wrapped(message: &str, width: usize) -> Vec<String> {
    if width == 0 {
        return Vec::new();
    }
    let mut rows = Vec::new();
    let mut row = String::new();
    for word in message.split_whitespace() {
        // Server-controlled text, laid out every frame; the trim below is not leant on.
        let room = width.saturating_sub(row.chars().count());
        if row.is_empty() {
            row.push_str(word);
        } else if word.chars().count() < room {
            row.push(' ');
            row.push_str(word);
            continue;
        } else {
            rows.push(std::mem::take(&mut row));
            row.push_str(word);
        }
        // A word of its own longer than the view is cut into rows rather than lost off the edge.
        while row.chars().count() > width {
            let head: String = row.chars().take(width).collect();
            row = row.chars().skip(width).collect();
            rows.push(head);
        }
    }
    if !row.is_empty() {
        rows.push(row);
    }
    rows
}

/// The span to draw for a diagnostic; a zero-width point covers the word it sits in or follows.
fn displayed_span(text: RopeSlice, range: Range) -> std::ops::Range<usize> {
    let len = text.len_chars();
    if range.start < range.end {
        return range.start..range.end.min(len);
    }

    // Stay on the point's own line.
    let point = range.start.min(len);
    let line = text.char_to_line(point);
    let line_start = text.line_to_char(line);
    let line_end = text.line_to_char((line + 1).min(text.len_lines())).max(line_start);

    let word = word_at(text, point);
    if !word.is_empty() {
        return word;
    }

    // The token that broke parsing is behind a point on whitespace or punctuation.
    let before = skip_back_while(text, point, line_start, |c| c.is_whitespace());
    if before > line_start {
        let word = word_at(text, before - 1);
        if !word.is_empty() {
            return word;
        }
    }

    if point < line_end {
        return point..point + 1;
    }
    // At the end of the document the character behind carries the mark.
    point.saturating_sub(1)..point
}

fn skip_back_while(
    text: RopeSlice,
    pos: usize,
    floor: usize,
    keep: impl Fn(char) -> bool,
) -> usize {
    let mut start = pos.min(text.len_chars());
    while start > floor && keep(text.char(start - 1)) {
        start -= 1;
    }
    start
}

const SIGN_ORDER: i32 = -20;

fn sign(severity: Severity) -> &'static str {
    match severity {
        Severity::Error => "●",
        Severity::Warning => "▲",
        Severity::Information => "■",
        Severity::Hint => "▪",
    }
}

pub struct DiagnosticGutter;

impl GutterRenderer for DiagnosticGutter {
    fn width(&self, _: Ctx<'_, Global>, _: DocumentView<'_>, _: &GutterLines) -> u16 {
        1
    }

    fn on_line(
        &self,
        ctx: Ctx<'_, Global>,
        doc: DocumentView<'_>,
        _: &GutterLines,
        line: &GutterLine,
        items: &mut Vec<GutterItem>,
    ) {
        let worst = (!line.is_virtual && !line.is_soft_wrapped)
            .then(|| worst_on_line(doc, line.doc_line))
            .flatten();

        // Always one cell, blank or not.
        let span = match worst {
            Some(severity) => Span::styled(
                sign(severity),
                Style::new().fg(ctx.runtime().theme().fg(severity.style_key())),
            ),
            None => Span::raw(" "),
        };
        items.push(GutterItem { order: SIGN_ORDER, span });
    }
}

fn worst_on_line(doc: DocumentView<'_>, doc_line: usize) -> Option<Severity> {
    let line_range = line_chars(doc.text, doc_line)?;
    let tree = doc.marks.get::<Diagnostics>()?;
    tree.overlapping_with(line_range)
        .filter(|(mark, _)| mark.is_valid())
        .map(|(_, diagnostic)| diagnostic.severity)
        .min()
}

/// The char range a document line covers, including its newline; the last runs one past the end.
fn line_chars(rope: RopeSlice<'_>, doc_line: usize) -> Option<Range> {
    if doc_line >= rope.len_lines() {
        return None;
    }
    let start = rope.line_to_char(doc_line);
    let end = if doc_line + 1 < rope.len_lines() {
        rope.line_to_char(doc_line + 1)
    } else {
        rope.len_chars() + 1
    };
    Some(Range { start, end: end.max(start) })
}

#[cfg(test)]
mod tests {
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
}

#[cfg(test)]
mod layout_tests {
    use keydo_core::config::EditorConfig;
    use keydo_core::extensions::Extensions;
    use keydo_core::mark::store::MarkStore;
    use keydo_core::test::engine::providing;
    use keydo_core::theme::ui;
    use keydo_core::tui::widget::document::formatter::TextFormat;
    use keydo_core::tui::widget::document::layout::RowAlign;
    use keydo_types::WindowId;
    use ropey::Rope;

    use super::*;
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
    fn rows_at(
        text: &str,
        marked: &[(Range, Diagnostic)],
        cursor: usize,
        width: u16,
    ) -> Vec<String> {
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
                assert_eq!(
                    line.align,
                    RowAlign::View,
                    "a message is about the text, not part of it"
                );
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
        let marked =
            [(Range { start: 1, end: 1 }, diagnostic(Severity::Error, "expected R_CURLY"))];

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
        let deprecated =
            Diagnostic { deprecated: true, ..diagnostic(Severity::Warning, "use new()") };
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
}
