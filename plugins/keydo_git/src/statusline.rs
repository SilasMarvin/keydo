//! Status-line segments. Heavy git work never runs here — segments only read values the
//! worker already cached into the buffer bag (branch) or the shared state (diff base).

use keydo_core::extensions::Extensible;
use keydo_core::plugin::deps::ratatui::text::Line;
use keydo_core::tui::widget::RenderContext;
use keydo_status_line::Segment;

use crate::state::GitState;
use crate::state::shared;

/// The focused buffer's short branch name, from the cache the plugin maintains. `None`
/// when there's no active buffer, it's outside a repo, or the branch hasn't resolved yet.
pub fn branch_text(ctx: &RenderContext<'_>) -> Option<String> {
    let buffer_id = ctx.window().active_buffer_id()?;
    let buffer_arc = ctx.buffers().get(buffer_id)?;
    let buffer = buffer_arc.read();
    buffer.extensions().get::<GitState>()?.branch.clone()
}

/// The current diff base's short label (e.g. `HEAD`, `index`, `…main`).
pub fn diff_base_text(_ctx: &RenderContext<'_>) -> String {
    shared().diff_base.read().label()
}

/// Whether the focused buffer's repo has uncommitted changes (from the cache).
pub fn is_dirty(ctx: &RenderContext<'_>) -> bool {
    let Some(buffer_id) = ctx.window().active_buffer_id() else {
        return false;
    };
    let Some(buffer_arc) = ctx.buffers().get(buffer_id) else {
        return false;
    };
    buffer_arc.read().extensions().get::<GitState>().is_some_and(|state| state.dirty)
}

/// The unstyled branch-name segment.
pub fn branch() -> Segment {
    Segment::new(|ctx| branch_text(ctx).map(Line::from))
}

/// The unstyled diff-base segment.
pub fn diff_base() -> Segment {
    Segment::new(|ctx| Some(Line::from(diff_base_text(ctx))))
}

/// A dot when the working tree is dirty, nothing when clean.
pub fn dirty() -> Segment {
    Segment::new(|ctx| is_dirty(ctx).then(|| Line::from("●")))
}
