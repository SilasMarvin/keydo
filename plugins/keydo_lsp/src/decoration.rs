//! Drawing diagnostics: a squiggle under every diagnosed range, and the message for the
//! range the cursor is in.
//!
//! Both read the buffer's `lsp.diagnostics` marks, which is the whole point of storing them
//! there — the ranges have already followed every edit since the server last published.

use keydo_core::plugin::deps::ratatui::style::Color;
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

/// Above syntax, below the git overlay's line backgrounds — a squiggle should survive a diff
/// highlight, and it does, because range and line highlights compose rather than compete.
const DIAGNOSTIC_PRIORITY: i32 = 200;

pub struct DiagnosticDecorationProvider;

impl DiagnosticDecorationProvider {
    /// The theme's style for `severity`, or a curl-less fallback for themes without
    /// `diagnostic.*` keys. A foreground would erase syntax highlighting, so the fallback
    /// underlines instead of recoloring.
    fn style(cx: &DecorationContext, severity: Severity) -> Style {
        cx.theme.try_get(severity.theme_key()).unwrap_or_else(|| {
            let color = match severity {
                Severity::Error => Color::Red,
                Severity::Warning => Color::Yellow,
                Severity::Information => Color::Blue,
                Severity::Hint => Color::Cyan,
            };
            Style::new().underline_color(color).underlined()
        })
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

        let last_line = cx.text.len_lines().saturating_sub(1);
        let visible = Range {
            start: cx.text.line_to_char(cx.visible_doc_lines.start.min(last_line)),
            end: cx.text.line_to_char(cx.visible_doc_lines.end.min(last_line)),
        };

        let cursor = cx.selection.primary().cursor(cx.text);
        let mut at_cursor: Option<(Severity, &Diagnostic)> = None;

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
                // Worst severity wins the one line there is room for.
                if at_cursor.is_none_or(|(worst, _)| diagnostic.severity < worst) {
                    at_cursor = Some((diagnostic.severity, diagnostic));
                }
            }
        }

        if let Some((severity, diagnostic)) = at_cursor {
            let anchor = cx.text.char_to_line(cursor.min(cx.text.len_chars()));
            let style = Self::style(cx, severity).underline_color(Color::Reset);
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

    let point = range.start.min(len);
    let start = word_start(text, point);
    let end = word_end(text, point);
    if start < end {
        return start..end;
    }

    // The point is on whitespace or punctuation. The token that broke parsing is behind it.
    let before = skip_back_while(text, point, |c| c.is_whitespace());
    let start = word_start(text, before);
    if start < before {
        return start..before;
    }

    point..(point + 1).min(len)
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn word_start(text: RopeSlice, pos: usize) -> usize {
    skip_back_while(text, pos, is_word)
}

fn word_end(text: RopeSlice, pos: usize) -> usize {
    let mut end = pos;
    while end < text.len_chars() && is_word(text.char(end)) {
        end += 1;
    }
    end
}

/// Walks left from `pos` while `keep` holds for the character before it.
fn skip_back_while(text: RopeSlice, pos: usize, keep: impl Fn(char) -> bool) -> usize {
    let mut start = pos.min(text.len_chars());
    while start > 0 && keep(text.char(start - 1)) {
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
    fn a_point_at_the_end_of_an_empty_document_draws_nothing_out_of_bounds() {
        let rope = Rope::from_str("");
        assert_eq!(displayed_span(rope.slice(..), Range { start: 0, end: 0 }), 0..0);
    }

    #[test]
    fn a_range_past_the_end_is_clamped() {
        assert_eq!(span("abc", 1, 99), 1..3);
    }
}
