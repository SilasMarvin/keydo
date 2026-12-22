//! Gutter change bars: a thin colored sign in the margin for each added/modified/deleted
//! line, always on. Reads the per-buffer [`GitState`] hunks through the render context.

use keydo_core::context::Ctx;
use keydo_core::context::Global;
use keydo_core::plugin::deps::ratatui::style::Color;
use keydo_core::plugin::deps::ratatui::style::Style;
use keydo_core::plugin::deps::ratatui::text::Span;
use keydo_core::theme::scope;
use keydo_core::tui::widget::document::gutter::GutterItem;
use keydo_core::tui::widget::document::gutter::GutterLine;
use keydo_core::tui::widget::document::gutter::GutterLines;
use keydo_core::tui::widget::document::gutter::GutterRenderer;
use keydo_core::tui::widget::document::provider::DocumentView;

use crate::diff::DiffHunk;
use crate::diff::HunkKind;
use crate::state::GitState;

/// Sort left of the line-number gutter (which uses order 0).
const SIGN_ORDER: i32 = -10;

/// The sign, if any, for a document line: modified/added lines match their hunk range;
/// a deletion is marked on the line just below the removed text (`new_lines.start`).
fn sign_for_line(hunks: &[DiffHunk], line: usize) -> Option<HunkKind> {
    for hunk in hunks {
        match hunk.kind {
            HunkKind::Deleted => {
                if hunk.new_lines.start == line {
                    return Some(HunkKind::Deleted);
                }
            }
            kind => {
                if hunk.new_lines.contains(&line) {
                    return Some(kind);
                }
            }
        }
    }
    None
}

#[derive(Default)]
pub struct GitSignsGutter;

impl GitSignsGutter {
    pub fn new() -> Self {
        Self
    }
}

impl GutterRenderer for GitSignsGutter {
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
        // Always emit exactly one 1-cell item so the column stays a fixed width and the
        // line-number gutter to its right never shifts. Virtual/soft-wrapped rows and
        // unchanged lines get a blank.
        let kind = (!line.is_virtual && !line.is_soft_wrapped)
            .then(|| {
                let state = doc.buffer_ext.get::<GitState>()?;
                sign_for_line(&state.hunks, line.doc_line)
            })
            .flatten();

        let span = match kind {
            None => Span::raw(" "),
            Some(kind) => {
                let (glyph, key, fallback) = match kind {
                    HunkKind::Added => ("▎", scope::DIFF_PLUS, Color::Green),
                    HunkKind::Modified => ("▎", scope::DIFF_DELTA, Color::Yellow),
                    HunkKind::Deleted => ("▁", scope::DIFF_MINUS, Color::Red),
                };
                let color = ctx
                    .runtime()
                    .theme()
                    .try_get(key)
                    .and_then(|style| style.fg.or(style.bg))
                    .unwrap_or(fallback);
                Span::styled(glyph, Style::new().fg(color))
            }
        };
        items.push(GutterItem { order: SIGN_ORDER, span });
    }
}
