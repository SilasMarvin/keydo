//! The inline diff overlay: added/modified lines highlighted full-width, deleted base
//! lines shown as virtual lines at the deletion gap.

use std::sync::Arc;
use std::sync::atomic::Ordering;

use keydo_core::context::Ctx;
use keydo_core::context::Global;
use keydo_core::plugin::deps::ratatui::style::Style;
use keydo_core::theme::StyleKey;
use keydo_core::theme::Theme;
use keydo_core::theme::ui;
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
const REMOVED_LINE: StyleKey = ui::DIFF_MINUS_LINE;

/// A line's tint alone, so its syntax highlighting survives a foreground the theme sets.
fn line_tint(theme: &Theme, key: StyleKey) -> Style {
    Style { bg: theme.get(key).bg, ..Style::new() }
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
        let theme = ctx.runtime().theme();
        let plus = line_tint(theme, ui::DIFF_PLUS_LINE);
        let delta = line_tint(theme, ui::DIFF_DELTA_LINE);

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
    use keydo_core::plugin::deps::ratatui::style::Color;

    use super::*;

    #[test]
    fn a_line_is_tinted_without_repainting_its_text() {
        let tint = Color::Rgb(1, 2, 3);
        let mut theme = Theme::default();
        theme.set(ui::DIFF_PLUS_LINE, Style::new().fg(Color::Green).bg(tint));

        assert_eq!(line_tint(&theme, ui::DIFF_PLUS_LINE), Style::new().bg(tint));
        assert_eq!(line_tint(&theme, ui::DIFF_DELTA_LINE), Style::new());
    }
}
