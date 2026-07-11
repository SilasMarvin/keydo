//! GitHub-style blame gutter: a wide leftmost column showing, for each line, the commit
//! that last touched it — `date · author · summary`. Info renders only on the first line of
//! each commit run (continuation lines are blank), so consecutive lines from one commit
//! read as a single block. Toggled globally, off by default; blame data is cached per
//! buffer in [`GitState`] and computed on a worker (see `request_blame`).

use std::sync::atomic::Ordering;

use keydo_core::action::KeydoAction;
use keydo_core::action::PluginActionOutcome;
use keydo_core::action::PluginActionResult;
use keydo_core::action::PluginTarget;
use keydo_core::context::ExecutionContext;
use keydo_core::extensions::Extensible;
use keydo_core::plugin::deps::ratatui::style::Color;
use keydo_core::plugin::deps::ratatui::style::Style;
use keydo_core::plugin::deps::ratatui::text::Span;
use keydo_core::register_action;
use keydo_core::tui::widget::RenderContext;
use keydo_core::tui::widget::document::gutter::GutterContext;
use keydo_core::tui::widget::document::gutter::GutterItem;
use keydo_core::tui::widget::document::gutter::GutterLineContext;
use keydo_core::tui::widget::document::gutter::GutterRenderer;

use crate::GitPlugin;
use crate::recompute_all_blame;
use crate::repo::BlameLineInfo;
use crate::state::GitState;
use crate::state::shared;

/// Column field widths: relative date (right-aligned), author, and commit summary.
const DATE_W: usize = 4;
const AUTHOR_W: usize = 14;
const SUMMARY_W: usize = 20;
/// A box-drawing separator between the blame column and the rest of the gutter, so the eye
/// has a clear boundary (display width 3: space, bar, space).
const SEP: &str = " │ ";
const SEP_W: u16 = 3;
/// Total reserved width: the three fields, their single-space gaps, and the separator.
const BLAME_WIDTH: u16 = (DATE_W + 1 + AUTHOR_W + 1 + SUMMARY_W) as u16 + SEP_W;

/// Sort leftmost — before the change signs (-10) and line numbers (0) — mirroring GitHub,
/// where blame is the far-left column.
const BLAME_ORDER: i32 = -20;

/// Left-align `s` in `width`, padding with spaces or truncating with an ellipsis.
fn cell(s: &str, width: usize) -> String {
    if s.chars().count() <= width {
        format!("{s:<width$}")
    } else {
        let mut out: String = s.chars().take(width.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

/// Right-align `s` in `width` (dates always fit).
fn rcell(s: &str, width: usize) -> String {
    if s.chars().count() >= width {
        s.chars().take(width).collect()
    } else {
        format!("{s:>width$}")
    }
}

/// The blame column body (fixed width, no separator) for a line's info — blank on
/// continuation lines so a commit run reads as one block.
fn blame_body(info: Option<&BlameLineInfo>) -> String {
    let (date, author, summary) = match info {
        Some(info) => (info.date.as_str(), info.author.as_str(), info.summary.as_str()),
        None => ("", "", ""),
    };
    format!("{} {} {}", rcell(date, DATE_W), cell(author, AUTHOR_W), cell(summary, SUMMARY_W))
}

#[derive(Default)]
pub struct BlameGutter;

impl BlameGutter {
    pub fn new() -> Self {
        Self
    }
}

impl GutterRenderer for BlameGutter {
    fn enabled(&self, _render_ctx: &RenderContext, _ctx: &GutterContext<'_>) -> bool {
        shared().blame_visible.load(Ordering::Relaxed)
    }

    fn width(&self, _ctx: &GutterContext<'_>) -> u16 {
        BLAME_WIDTH
    }

    fn on_line(
        &mut self,
        render_ctx: &RenderContext,
        gutter_ctx: &GutterContext<'_>,
        line_ctx: &GutterLineContext,
        items: &mut Vec<GutterItem>,
    ) {
        // Blame info shows only on the first line of a commit run; blanks elsewhere. The
        // body + separator always sum to the reserved width so the column stays fixed and
        // the `│` runs unbroken down the whole gutter.
        let info = (!line_ctx.is_virtual && !line_ctx.is_soft_wrapped)
            .then(|| {
                let buffer = render_ctx.buffers().get(gutter_ctx.buffer_id)?;
                let guard = buffer.read();
                guard.extensions().get::<GitState>()?.blame.get(line_ctx.doc_line)?.clone()
            })
            .flatten();

        let theme = render_ctx.runtime().theme();
        let text_fg = theme.try_get("ui.text.muted").and_then(|s| s.fg).unwrap_or(Color::DarkGray);
        let sep_fg = theme.try_get("ui.linenr").and_then(|s| s.fg).unwrap_or(Color::DarkGray);

        items.push(GutterItem {
            order: BLAME_ORDER,
            span: Span::styled(blame_body(info.as_ref()), Style::new().fg(text_fg)),
        });
        items.push(GutterItem {
            order: BLAME_ORDER,
            span: Span::styled(SEP, Style::new().fg(sep_fg)),
        });
    }
}

/// Toggle the blame gutter for every buffer. Turning it on kicks off blame computation for
/// all open buffers (blame never runs while hidden).
pub struct ToggleBlame;

impl KeydoAction for ToggleBlame {
    const ID: &'static str = "keydo_git.toggle_blame";
    const TITLE: &'static str = "Toggle Blame";
    const DESCRIPTION: &'static str = "Show or hide the GitHub-style blame gutter.";
    const CATEGORY: &'static str = "Git";
    type Params = ();
    type Target = PluginTarget<GitPlugin>;
}

register_action!(ToggleBlame, toggle_blame);

fn toggle_blame(_payload: &(), ctx: &mut dyn ExecutionContext) -> PluginActionResult {
    let shared = shared();
    let now = !shared.blame_visible.load(Ordering::Relaxed);
    shared.blame_visible.store(now, Ordering::Relaxed);
    if now {
        recompute_all_blame(ctx);
    }
    Ok(PluginActionOutcome::Done)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(author: &str, summary: &str) -> BlameLineInfo {
        BlameLineInfo { author: author.into(), date: "3w".into(), summary: summary.into() }
    }

    /// The body must always be exactly `BLAME_WIDTH - SEP_W` columns, or the `│` and the
    /// gutters to its right would misalign line to line.
    #[test]
    fn body_is_always_the_reserved_width() {
        let expected = (BLAME_WIDTH - SEP_W) as usize;
        let long = info("A Very Long Contributor Name", "A summary that runs well past the column");
        for body in [
            blame_body(None),
            blame_body(Some(&info("Silas Marvin", "Fix it"))),
            blame_body(Some(&long)),
        ] {
            assert_eq!(body.chars().count(), expected, "body {body:?} must be {expected} cols");
        }
    }

    #[test]
    fn overlong_fields_get_an_ellipsis() {
        let body = blame_body(Some(&info("A Very Long Contributor Name", "short")));
        assert!(body.contains('…'), "a name past {AUTHOR_W} cols should be ellipsized: {body:?}");
    }

    #[test]
    fn short_name_is_not_truncated() {
        // "Silas Marvin" (12) fits within AUTHOR_W (14) — the regression that showed "Silas Ma".
        let body = blame_body(Some(&info("Silas Marvin", "Fix it")));
        assert!(body.contains("Silas Marvin"), "full name should survive: {body:?}");
    }
}
