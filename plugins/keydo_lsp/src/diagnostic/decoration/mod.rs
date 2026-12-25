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
mod tests;
