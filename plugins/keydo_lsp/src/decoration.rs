//! Drawing diagnostics: a squiggle under every diagnosed range, and the message for the
//! range the cursor is in.
//!
//! Both read the buffer's `lsp.diagnostics` marks, which is the whole point of storing them
//! there — the ranges have already followed every edit since the server last published.

use keydo_core::plugin::deps::ratatui::style::Style;
use keydo_core::tui::widget::document::decoration::DecorationContext;
use keydo_core::tui::widget::document::decoration::DecorationProvider;
use keydo_core::tui::widget::document::decoration::DecorationSink;
use keydo_core::tui::widget::document::decoration::VirtualLine;
use keydo_stdx::range::Range;
use ropey::RopeSlice;

use crate::diagnostic::Diagnostic;
use crate::diagnostic::Diagnostics;
use crate::diagnostic::Severity;

/// Above syntax and above the git overlay's line backgrounds (100). Being above them costs
/// the diff nothing: overlapping styles patch low to high rather than replace, and a squiggle
/// sets only underline attributes, so the diff's background shows through it.
const DIAGNOSTIC_PRIORITY: i32 = 200;

pub struct DiagnosticDecorationProvider;

impl DiagnosticDecorationProvider {
    /// The theme's style for `severity`, or an underline in the severity's own colour for a
    /// theme without `diagnostic.*` keys. A foreground would erase syntax highlighting, so the
    /// fallback underlines instead of recolouring.
    fn style(cx: &DecorationContext, severity: Severity) -> Style {
        cx.theme
            .try_get(severity.theme_key())
            .unwrap_or_else(|| Style::new().underline_color(severity.color(cx.theme)).underlined())
    }
}

impl DecorationProvider for DiagnosticDecorationProvider {
    fn enabled(&self, cx: &DecorationContext) -> bool {
        cx.marks.get::<Diagnostics>().is_some_and(|tree| !tree.is_empty())
    }

    fn decorate(&self, cx: &DecorationContext, sink: &mut DecorationSink) {
        let Some(tree) = cx.marks.get::<Diagnostics>() else {
            return;
        };

        // The end runs past the end of the last visible line, not to its start. Clamping it
        // to `line_to_char(last_line)` stops one line short, and since the query is half-open
        // a diagnostic on the final line of a file with no trailing newline falls outside it —
        // leaving a gutter sign with no squiggle and no message to explain it.
        let last_line = cx.text.len_lines().saturating_sub(1);
        let visible = Range {
            start: cx.text.line_to_char(cx.visible_doc_lines.start.min(last_line)),
            end: visible_end(cx.text, cx.visible_doc_lines.end.saturating_sub(1).min(last_line)),
        };

        let cursor = cx.selection.primary().cursor(cx.text);
        // Ranked rather than compared by severity alone: marks sharing a start come out of the
        // tree in an unspecified order, so anything it leaves tied would flip between
        // publishes. Worst severity, then the narrowest span, then the label.
        let mut at_cursor: Option<((Severity, usize, String), &Diagnostic)> = None;

        for (mark, diagnostic) in tree.overlapping_with(visible) {
            if !mark.is_valid() {
                continue;
            }
            let span = displayed_span(cx.text, mark.range);
            sink.range_highlight(
                span.clone(),
                Self::style(cx, diagnostic.severity),
                DIAGNOSTIC_PRIORITY,
            );

            // Count the closing edge: the cursor usually sits just past the token it is on.
            if cursor >= span.start && cursor <= span.end {
                // One line is all there is room for, so the worst of them wins it.
                let rank = (diagnostic.severity, span.end - span.start, diagnostic.label());
                if at_cursor.as_ref().is_none_or(|(worst, _)| rank < *worst) {
                    at_cursor = Some((rank, diagnostic));
                }
            }
        }

        if let Some(((severity, ..), diagnostic)) = at_cursor {
            let anchor = cx.text.char_to_line(cursor.min(cx.text.len_chars()));
            // The message is text of its own rather than an annotation on the code, so it
            // takes the severity as a foreground; the squiggle's underline belongs to the
            // range it runs under, not here.
            let style = Style::new().fg(severity.color(cx.theme));
            sink.virtual_lines(
                anchor,
                vec![VirtualLine { spans: vec![(diagnostic.label(), style)] }],
                DIAGNOSTIC_PRIORITY,
            );
        }
    }
}

/// The span to draw for a diagnostic.
///
/// A range with width is drawn as given. A zero-width one is not: rust-analyzer reports every
/// syntax error as a point just past the token that broke parsing, and a point draws nothing.
/// Widening by one character to the right is not enough either — that lands on the space after
/// the token. Cover the word the point sits in or follows, which is the thing the server is
/// actually complaining about, and fall back to one character when there is no word to find.
fn displayed_span(text: RopeSlice, range: Range) -> std::ops::Range<usize> {
    let len = text.len_chars();
    if range.start < range.end {
        return range.start..range.end.min(len);
    }

    // Whatever is drawn stays on the point's own line. Reaching onto the line above would
    // put the squiggle where the user is not looking — and a syntax error at the start of a
    // line is exactly the case where the scan below would do that.
    let point = range.start.min(len);
    let line = text.char_to_line(point);
    let line_start = text.line_to_char(line);
    let line_end = text.line_to_char((line + 1).min(text.len_lines())).max(line_start);

    let start = word_start(text, point, line_start);
    let end = word_end(text, point, line_end);
    if start < end {
        return start..end;
    }

    // The point is on whitespace or punctuation. The token that broke parsing is behind it.
    let before = skip_back_while(text, point, line_start, |c| c.is_whitespace());
    let start = word_start(text, before, line_start);
    if start < before {
        return start..before;
    }

    point..(point + 1).min(line_end).max(point)
}

/// Where a mark query covering up to `line` ends.
///
/// One past the line's terminator, and one past the end of the document on the last line: the
/// query is half-open, so an end of exactly `len_chars` would drop a zero-width diagnostic
/// sitting at the very end — which is where rust-analyzer reports an unclosed brace.
fn visible_end(text: RopeSlice, line: usize) -> usize {
    if line + 1 < text.len_lines() { text.line_to_char(line + 1) } else { text.len_chars() + 1 }
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn word_start(text: RopeSlice, pos: usize, floor: usize) -> usize {
    skip_back_while(text, pos, floor, is_word)
}

fn word_end(text: RopeSlice, pos: usize, ceiling: usize) -> usize {
    let mut end = pos;
    while end < ceiling && is_word(text.char(end)) {
        end += 1;
    }
    end
}

/// Walks left from `pos` while `keep` holds for the character before it, stopping at `floor`.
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

#[cfg(test)]
mod tests {
    use ropey::Rope;

    use super::*;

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
        // rust-analyzer's "expected an item" lands on the space after the offending token.
        assert_eq!(span("ZZZpub mod action;", 6, 6), 0..6);
    }

    #[test]
    fn a_point_inside_a_word_covers_the_whole_word() {
        assert_eq!(span("alpha beta", 7, 7), 6..10);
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
        // Deleting `use keydo_server_common:` leaves `:KeydoServer;` — the error is a point
        // at the colon, and the word behind it is on the previous line.
        let text = "use keydo_loader::config;\n:KeydoServer;\n";
        let point =
            text.find(':').unwrap() + text[text.find(':').unwrap()..].find('\n').unwrap() + 1;
        assert_eq!(span(text, point, point), point..point + 1, "the colon itself, nothing above");
    }

    #[test]
    fn a_point_on_an_empty_line_draws_nothing_from_the_line_above() {
        let text = "fn main() {}\n\nlet x = 1;\n";
        let empty = 13;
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

    /// `fn main() {` with no closing brace: rust-analyzer reports the missing one as a point
    /// at the very end of the document. The mark query is half-open, so a visible range that
    /// stopped at `len_chars` left it out and the file's only error had no message.
    #[test]
    fn the_visible_range_reaches_past_a_point_at_the_end_of_the_document() {
        let rope = Rope::from_str("fn main() {");
        let text = rope.slice(..);

        let end = visible_end(text, text.len_lines() - 1);

        assert!(end > text.len_chars(), "a point at {} has to be inside", text.len_chars());
    }
}
