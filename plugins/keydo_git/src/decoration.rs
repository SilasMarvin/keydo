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

/// Resolve a diff theme key, falling back to a hardcoded style when the theme is silent.
fn diff_style(cx: &DecorationContext, key: &str, fallback: Style) -> Style {
    cx.theme.try_get(key).unwrap_or(fallback)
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
        let plus = diff_style(cx, "diff.plus", Style::new().bg(Color::Rgb(20, 48, 28)));
        let delta = diff_style(cx, "diff.delta", Style::new().bg(Color::Rgb(48, 40, 16)));
        let minus = diff_style(
            cx,
            "diff.minus",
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
