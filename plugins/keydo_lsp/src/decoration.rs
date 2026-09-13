//! Drawing diagnostics: a squiggle under every diagnosed range, and the message for the
//! range the cursor is in.
//!
//! Both read the buffer's `lsp.diagnostics` marks, which is the whole point of storing them
//! there — the ranges have already followed every edit since the server last published.

use keydo_core::mark::Mark;
use keydo_core::plugin::deps::ratatui::style::Color;
use keydo_core::plugin::deps::ratatui::style::Style;
use keydo_core::tui::widget::document::decoration::DecorationContext;
use keydo_core::tui::widget::document::decoration::DecorationProvider;
use keydo_core::tui::widget::document::decoration::DecorationSink;
use keydo_core::tui::widget::document::decoration::VirtualLine;
use keydo_stdx::range::Range;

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
            let style = Self::style(cx, diagnostic.severity);
            // A zero-width diagnostic (an insertion point) would draw nothing; widen it by
            // one so the squiggle is visible, which is what every other editor does.
            let end = mark.range.end.max(mark.range.start + 1).min(cx.text.len_chars());
            sink.range_highlight(mark.range.start..end, style, DIAGNOSTIC_PRIORITY);

            if contains_cursor(mark, cursor) {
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

/// Whether `cursor` sits inside `mark`, counting the closing edge so a diagnostic ending at
/// the cursor still reports — the cursor is usually just past the token it is on.
fn contains_cursor(mark: Mark, cursor: usize) -> bool {
    cursor >= mark.range.start && cursor <= mark.range.end
}
