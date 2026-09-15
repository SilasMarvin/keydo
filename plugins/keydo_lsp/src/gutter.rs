//! A sign in the margin for each line a server has something to say about.
//!
//! The squiggle says where in a line the problem is; this says *that there is one* on a line
//! you may not be looking at, which is what makes a file's problems findable by scrolling
//! rather than by reading. Worst severity wins when a line has several — an error and a hint
//! on one line is an error line.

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
        // Always one cell, blank or not, so the columns to the right never shift as
        // diagnostics come and go.
        let worst = (!line_ctx.is_virtual && !line_ctx.is_soft_wrapped)
            .then(|| worst_on_line(render_ctx, gutter_ctx, line_ctx.doc_line))
            .flatten();

        let span = match worst {
            // The theme's `diagnostic.*` style is an underline meant to run beneath text, and
            // a sign has nothing to run beneath: taken as-is it draws with no foreground at
            // all, which makes an error and a hint the same shape in the same colour.
            Some(severity) => Span::styled(
                sign(severity),
                Style::new().fg(severity.color(render_ctx.runtime().theme())),
            ),
            None => Span::raw(" "),
        };
        items.push(GutterItem { order: SIGN_ORDER, span });
    }
}

/// The worst severity among the diagnostics touching `doc_line`.
fn worst_on_line(
    render_ctx: &ViewContext,
    gutter_ctx: &GutterContext<'_>,
    doc_line: usize,
) -> Option<Severity> {
    let line_range = line_chars(gutter_ctx.rope, doc_line)?;
    let buffer = render_ctx.buffers().get(gutter_ctx.buffer_id)?;
    // A read lock: this runs inside the document's own render, which is already holding one.
    // Asking for a write here deadlocks the editor rather than failing.
    let guard = buffer.read();
    let tree = guard.marks.get::<Diagnostics>()?;
    tree.overlapping_with(Range { start: line_range.start, end: line_range.end })
        .filter(|(mark, _)| mark.is_valid())
        .map(|(_, diagnostic)| diagnostic.severity)
        .min()
}

/// The char range a document line covers, including its newline so a diagnostic sitting at the
/// very end of a line still counts as being on it.
///
/// The last line runs one char past the end of the document. The mark query is half-open, so
/// an end of exactly `len_chars` would drop a zero-width diagnostic sitting right at the end —
/// which is where rust-analyzer reports an unclosed brace, and the line it is on is exactly
/// the one the user needs a sign against.
fn line_chars(rope: RopeSlice<'_>, doc_line: usize) -> Option<std::ops::Range<usize>> {
    if doc_line >= rope.len_lines() {
        return None;
    }
    let start = rope.line_to_char(doc_line);
    let end = if doc_line + 1 < rope.len_lines() {
        rope.line_to_char(doc_line + 1)
    } else {
        rope.len_chars() + 1
    };
    Some(start..end.max(start))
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

    /// `fn main() {` with no closing brace: rust-analyzer reports the missing one as a point
    /// at the very end. The mark query is half-open, so a last line stopping at `len_chars`
    /// left that point out and the one line with a problem on it carried no sign.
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
