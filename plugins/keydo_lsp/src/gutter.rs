//! A sign in the margin for each line a server has something to say about.
//!
//! The squiggle says where in a line the problem is; this says *that there is one* on a line
//! you may not be looking at. Worst severity wins when a line has several.

use keydo_core::plugin::deps::ratatui::style::Style;
use keydo_core::plugin::deps::ratatui::text::Span;
use keydo_core::tui::widget::ViewContext;
use keydo_core::tui::widget::document::gutter::GutterContext;
use keydo_core::tui::widget::document::gutter::GutterItem;
use keydo_core::tui::widget::document::gutter::GutterLineContext;
use keydo_core::tui::widget::document::gutter::GutterRenderer;
use keydo_stdx::range::Range;
use ropey::RopeSlice;

use crate::diagnostic::Diagnostics;
use crate::diagnostic::Severity;

/// Left of the git signs (-10) and the line numbers (0): a diagnostic is about the line as a
/// whole, so it reads first.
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

        // Always one cell, blank or not, so the columns to the right never shift as
        // diagnostics come and go.
        let span = match worst {
            // A `diagnostic.*` style is an underline meant to run beneath text and often
            // carries no foreground, so take only the severity's colour.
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
    // Read, never write: this runs inside the document's own render, which already holds a
    // read lock, so asking for a write here deadlocks the editor rather than failing.
    let guard = buffer.read();
    let tree = guard.marks.get::<Diagnostics>()?;
    tree.overlapping_with(line_range)
        .filter(|(mark, _)| mark.is_valid())
        .map(|(_, diagnostic)| diagnostic.severity)
        .min()
}

/// The char range a document line covers, including its newline so a diagnostic sitting at the
/// very end of a line still counts as being on it.
///
/// The last line runs one char past the end of the document: the mark query is half-open, and
/// `len_chars` is exactly where rust-analyzer reports an unclosed brace.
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

    /// `Severity` is ordered worst-first so `min` is "the one that matters".
    #[test]
    fn the_worst_severity_on_a_line_is_the_one_shown() {
        let mut severities = [Severity::Hint, Severity::Error, Severity::Warning];
        severities.sort();

        assert_eq!(severities[0], Severity::Error);
        assert_eq!(severities.iter().copied().min(), Some(Severity::Error));
    }

    /// `fn main() {` with no closing brace: rust-analyzer reports the missing one as a point at
    /// `len_chars`, and the half-open query has to reach past it.
    #[test]
    fn the_last_line_reaches_past_the_end_so_a_point_there_still_counts() {
        let rope = Rope::from_str("fn main() {");

        let line = line_chars(rope.slice(..), 0).expect("the only line");

        assert!(line.end > rope.len_chars(), "a point at {} is on this line", rope.len_chars());
    }

    #[test]
    fn every_severity_has_a_sign_and_a_theme_key() {
        for severity in [Severity::Error, Severity::Warning, Severity::Information, Severity::Hint]
        {
            assert!(!sign(severity).is_empty());
            assert!(severity.theme_key().starts_with("diagnostic."));
        }
    }
}
