//! The inline diff overlay: added/modified lines highlighted full-width, deleted base
//! lines shown as virtual lines at the deletion gap.

use std::sync::Arc;
use std::sync::atomic::Ordering;

use keydo_core::plugin::deps::ratatui::style::Color;
use keydo_core::plugin::deps::ratatui::style::Style;
use keydo_core::tui::widget::document::decoration::DecorationContext;
use keydo_core::tui::widget::document::decoration::DecorationProvider;
use keydo_core::tui::widget::document::decoration::DecorationSink;
use keydo_core::tui::widget::document::decoration::VirtualLine;

use crate::diff::HunkKind;
use crate::state::GitShared;
use crate::state::GitState;

/// Layer priority for diff decorations.
const DIFF_PRIORITY: i32 = 100;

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

/// Style a virtual (removed) line from a `diff.*` theme entry. This text carries no syntax
/// highlighting of its own, so the theme's foreground applies here; whatever the theme
/// leaves unset falls back.
fn virtual_line_style(themed: Option<Style>, fallback: Style) -> Style {
    themed.map_or(fallback, |style| fallback.patch(style))
}

pub struct DiffDecorationProvider {
    shared: Arc<GitShared>,
}

impl DiffDecorationProvider {
    pub fn new(shared: Arc<GitShared>) -> Self {
        Self { shared }
    }
}

impl DecorationProvider for DiffDecorationProvider {
    fn enabled(&self, _cx: &DecorationContext) -> bool {
        self.shared.inline_visible.load(Ordering::Relaxed)
    }

    fn decorate(&self, cx: &DecorationContext, sink: &mut DecorationSink) {
        let Some(state) = cx.buffer_ext.get::<GitState>() else {
            return;
        };
        let theme = |key| cx.theme.try_get(key);
        let plus =
            line_highlight_style(theme("diff.plus"), Style::new().bg(Color::Rgb(20, 48, 28)));
        let delta =
            line_highlight_style(theme("diff.delta"), Style::new().bg(Color::Rgb(48, 40, 16)));
        let minus = virtual_line_style(
            theme("diff.minus"),
            Style::new().fg(Color::Rgb(220, 120, 120)).bg(Color::Rgb(48, 20, 20)),
        );

        for hunk in &state.hunks {
            let highlight = match hunk.kind {
                HunkKind::Added => Some(plus),
                HunkKind::Modified => Some(delta),
                HunkKind::Deleted => None,
            };
            if let Some(style) = highlight {
                for line in hunk.new_lines.clone() {
                    sink.line_highlight(line, style, DIFF_PRIORITY);
                }
            }
            if !hunk.removed.is_empty() {
                // Anchor removed text at the last unchanged line before the gap; virtual
                // lines draw *after* their anchor.
                let anchor = hunk.new_lines.start.saturating_sub(1);
                let lines = hunk
                    .removed
                    .iter()
                    .map(|line| VirtualLine { spans: vec![(line.clone(), minus)] })
                    .collect();
                sink.virtual_lines(anchor, lines, DIFF_PRIORITY);
            }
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

    #[test]
    fn virtual_lines_take_the_theme_foreground_over_the_fallback() {
        let fallback = Style::new().fg(Color::Rgb(220, 120, 120)).bg(Color::Rgb(48, 20, 20));
        let style = virtual_line_style(Some(Style::new().fg(Color::Red)), fallback);

        assert_eq!(style.fg, Some(Color::Red), "no syntax fg to protect here");
        assert_eq!(style.bg, fallback.bg, "theme left the bg unset");

        assert_eq!(virtual_line_style(None, fallback), fallback, "silent theme ⇒ fallback");
    }
}
