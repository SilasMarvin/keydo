//! Drawing diagnostics: a squiggle under every diagnosed range, the message for the range the
//! cursor is in, and a sign in the margin for each line that has one. All read the buffer's
//! `lsp.diagnostics` marks.

use keydo_core::chars::char_is_word;
use keydo_core::plugin::deps::ratatui::style::Style;
use keydo_core::plugin::deps::ratatui::text::Span;
use keydo_core::tui::widget::ViewContext;
use keydo_core::tui::widget::document::decoration::DecorationContext;
use keydo_core::tui::widget::document::decoration::DecorationProvider;
use keydo_core::tui::widget::document::decoration::DecorationSink;
use keydo_core::tui::widget::document::decoration::VirtualLine;
use keydo_core::tui::widget::document::gutter::GutterContext;
use keydo_core::tui::widget::document::gutter::GutterItem;
use keydo_core::tui::widget::document::gutter::GutterLineContext;
use keydo_core::tui::widget::document::gutter::GutterRenderer;
use keydo_stdx::range::Range;
use ropey::RopeSlice;

use crate::diagnostic::Diagnostic;
use crate::diagnostic::Diagnostics;
use crate::diagnostic::Severity;

/// Above syntax and above the git overlay's line backgrounds.
const DIAGNOSTIC_PRIORITY: i32 = 200;

pub struct DiagnosticDecorationProvider;

impl DiagnosticDecorationProvider {
    /// The theme's style for `severity`, or an underline in its colour without `diagnostic.*`.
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

        // One past the last visible line, not its start: the mark query is half-open.
        let last_line = cx.text.len_lines().saturating_sub(1);
        let visible = Range {
            start: cx.text.line_to_char(cx.visible_doc_lines.start.min(last_line)),
            end: line_chars(cx.text, cx.visible_doc_lines.end.saturating_sub(1).min(last_line))
                .map_or(cx.text.len_chars() + 1, |line| line.end),
        };

        let cursor = cx.selection.primary().cursor(cx.text);
        // Marks sharing a start come out in an unspecified order: rank by severity, span, label.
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
            if (span.start..=span.end).contains(&cursor) {
                let rank = (diagnostic.severity, span.end - span.start, diagnostic.label());
                if at_cursor.as_ref().is_none_or(|(worst, _)| rank < *worst) {
                    at_cursor = Some((rank, diagnostic));
                }
            }
        }

        if let Some(((severity, ..), diagnostic)) = at_cursor {
            let anchor = cx.text.char_to_line(cursor.min(cx.text.len_chars()));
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
/// A range with width is drawn as given; a zero-width point covers the word it sits in or
/// follows, or one character.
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

    if point < line_end {
        return point..point + 1;
    }
    // Nothing ahead: at the very end of the document the character behind carries the mark.
    point.saturating_sub(1)..point
}

fn word_start(text: RopeSlice, pos: usize, floor: usize) -> usize {
    skip_back_while(text, pos, floor, char_is_word)
}

fn word_end(text: RopeSlice, pos: usize, ceiling: usize) -> usize {
    let mut end = pos;
    while end < ceiling && char_is_word(text.char(end)) {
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
    fn width(&self, _ctx: &GutterContext<'_>) -> u16 {
        1
    }

    fn on_line(
        &mut self,
        render_ctx: &ViewContext,
        gutter_ctx: &GutterContext<'_>,
        line_ctx: &GutterLineContext,
        items: &mut Vec<GutterItem>,
    ) {
        let worst = (!line_ctx.is_virtual && !line_ctx.is_soft_wrapped)
            .then(|| worst_on_line(render_ctx, gutter_ctx, line_ctx.doc_line))
            .flatten();

        // Always one cell, blank or not, so the columns to the right never shift.
        let span = match worst {
            // A `diagnostic.*` style often carries no foreground, so take the severity's own.
            Some(severity) => Span::styled(
                sign(severity),
                Style::new().fg(severity.color(render_ctx.runtime().theme())),
            ),
            None => Span::raw(" "),
        };
        items.push(GutterItem { order: SIGN_ORDER, span });
    }
}

fn worst_on_line(
    render_ctx: &ViewContext,
    gutter_ctx: &GutterContext<'_>,
    doc_line: usize,
) -> Option<Severity> {
    let line_range = line_chars(gutter_ctx.rope, doc_line)?;
    let buffer = render_ctx.buffers().get(gutter_ctx.buffer_id)?;
    // Read, never write: the render already holds a read lock, so a write here deadlocks.
    let guard = buffer.read();
    let tree = guard.marks.get::<Diagnostics>()?;
    tree.overlapping_with(line_range)
        .filter(|(mark, _)| mark.is_valid())
        .map(|(_, diagnostic)| diagnostic.severity)
        .min()
}

/// The char range a document line covers, including its newline.
///
/// The last line runs one char past the end of the document: the mark query is half-open.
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
        // The error is a point at the colon, and the word behind it is on the line above.
        let text = "use keydo_loader::config;\n:KeydoServer;\n";
        let point = text.find('\n').expect("the line break") + 1;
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

    /// Drawn forwards, a point at `len_chars` is zero-width and nothing appears.
    #[test]
    fn a_point_at_the_end_of_the_document_is_drawn_on_the_character_behind_it() {
        let text = Rope::from_str("fn main() {\n");
        let end = text.len_chars();

        let span = displayed_span(text.slice(..), Range { start: end, end });

        assert!(!span.is_empty(), "a diagnostic the user can see");
        assert_eq!(span, (end - 1)..end);
    }

    /// rust-analyzer reports an unclosed brace as a point at `len_chars`, past the last char.
    #[test]
    fn the_last_line_reaches_past_the_end_so_a_point_there_still_counts() {
        let rope = Rope::from_str("fn main() {");

        let line = line_chars(rope.slice(..), 0).expect("the only line");

        assert!(line.end > rope.len_chars(), "a point at {} is on this line", rope.len_chars());
    }
}
