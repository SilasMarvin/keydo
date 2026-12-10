//! The inline diff overlay: added/modified lines highlighted full-width, deleted base
//! lines shown as virtual lines at the deletion gap.

use std::sync::Arc;
use std::sync::atomic::Ordering;

use keydo_core::context::Ctx;
use keydo_core::context::Global;
use keydo_core::plugin::deps::ratatui::style::Color;
use keydo_core::plugin::deps::ratatui::style::Style;
use keydo_core::theme::ThemedStyle;
use keydo_core::tui::widget::document::decoration::DecorationProvider;
use keydo_core::tui::widget::document::decoration::DecorationSink;
use keydo_core::tui::widget::document::decoration::Visible;
use keydo_core::tui::widget::document::formatter::TextFormat;
use keydo_core::tui::widget::document::layout::LayoutProvider;
use keydo_core::tui::widget::document::layout::LayoutSink;
use keydo_core::tui::widget::document::layout::VirtualLine;
use keydo_core::tui::widget::document::provider::DocumentView;

use crate::diff::HunkKind;
use crate::state::GitShared;
use crate::state::GitState;

/// Layer priority for diff decorations.
const DIFF_PRIORITY: i32 = 100;

/// Removed lines carry no syntax highlighting of their own, so the theme's foreground applies.
const REMOVED_LINE: ThemedStyle = ThemedStyle::new("diff.minus");

/// Style a full-line highlight from a `diff.*` theme entry: background only, so the line's
/// syntax highlighting survives.
///
/// Most themes set `diff.*` as a foreground (`"diff.plus" = "green"`), which suits a sign
/// glyph but would repaint the whole line here. Only an explicit background wins over
/// `fallback`.
fn line_highlight_style(themed: Option<Style>, fallback: Style) -> Style {
    match themed.and_then(|style| style.bg) {
        Some(bg) => Style::new().bg(bg),
        None => fallback,
    }
}

/// Tints added and modified lines.
pub struct DiffDecorationProvider {
    shared: Arc<GitShared>,
}

impl DiffDecorationProvider {
    pub fn new(shared: Arc<GitShared>) -> Self {
        Self { shared }
    }
}

impl DecorationProvider for DiffDecorationProvider {
    fn enabled(&self, _: Ctx<'_, Global>, _: DocumentView<'_>) -> bool {
        self.shared.inline_visible.load(Ordering::Relaxed)
    }

    fn decorate(
        &self,
        ctx: Ctx<'_, Global>,
        doc: DocumentView<'_>,
        _: &Visible,
        sink: &mut DecorationSink,
    ) {
        let Some(state) = doc.buffer_ext.get::<GitState>() else {
            return;
        };
        let theme = |key| ctx.runtime().theme().try_get(key);
        let plus =
            line_highlight_style(theme("diff.plus"), Style::new().bg(Color::Rgb(20, 48, 28)));
        let delta =
            line_highlight_style(theme("diff.delta"), Style::new().bg(Color::Rgb(48, 40, 16)));

        for hunk in &state.hunks {
            let style = match hunk.kind {
                HunkKind::Added => plus,
                HunkKind::Modified => delta,
                HunkKind::Deleted => continue,
            };
            for line in hunk.new_lines.clone() {
                sink.line_highlight(line, style, DIFF_PRIORITY);
            }
        }
    }
}

/// Shows the base text a hunk removed, as rows at the gap it left.
pub struct RemovedLinesLayout {
    shared: Arc<GitShared>,
}

impl RemovedLinesLayout {
    pub fn new(shared: Arc<GitShared>) -> Self {
        Self { shared }
    }
}

impl LayoutProvider for RemovedLinesLayout {
    fn enabled(&self, _: Ctx<'_, Global>, _: DocumentView<'_>) -> bool {
        self.shared.inline_visible.load(Ordering::Relaxed)
    }

    fn layout(
        &self,
        _: Ctx<'_, Global>,
        doc: DocumentView<'_>,
        _: &TextFormat,
        sink: &mut LayoutSink,
    ) {
        let Some(state) = doc.buffer_ext.get::<GitState>() else {
            return;
        };
        for hunk in state.hunks.iter().filter(|hunk| !hunk.removed.is_empty()) {
            // Virtual lines draw after their anchor: the last unchanged line before the gap.
            let anchor = hunk.new_lines.start.saturating_sub(1);
            let lines = hunk
                .removed
                .iter()
                .map(|line| VirtualLine::text_aligned(vec![(line.as_str().into(), REMOVED_LINE)]))
                .collect();
            sink.virtual_lines(anchor, lines, DIFF_PRIORITY);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FALLBACK_BG: Color = Color::Rgb(20, 48, 28);

    #[test]
    fn a_foreground_only_theme_entry_does_not_repaint_the_line() {
        // How every shipped theme sets `diff.plus`: a foreground, no background.
        let themed = Some(Style::new().fg(Color::Green));
        let style = line_highlight_style(themed, Style::new().bg(FALLBACK_BG));

        assert_eq!(style.bg, Some(FALLBACK_BG), "keeps the fallback tint");
        assert_eq!(style.fg, None, "would otherwise override syntax highlighting");
    }

    #[test]
    fn an_explicit_theme_background_wins() {
        let themed = Some(Style::new().fg(Color::Green).bg(Color::Rgb(1, 2, 3)));
        let style = line_highlight_style(themed, Style::new().bg(FALLBACK_BG));

        assert_eq!(style.bg, Some(Color::Rgb(1, 2, 3)));
        assert_eq!(style.fg, None);
    }
}
