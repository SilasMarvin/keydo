//! Inline-diff visibility toggle. Visibility is a single global default ([`GitShared`]);
//! toggling flips it for every buffer at once (a plugin action can't reach a specific
//! editor's per-view state, but the decoration provider reads the global flag per frame).

use std::sync::atomic::Ordering;

use keydo_core::action::KeydoAction;
use keydo_core::action::PluginActionOutcome;
use keydo_core::action::PluginActionResult;
use keydo_core::action::PluginTarget;
use keydo_core::context::CtxMut;
use keydo_core::context::InWindow;
use keydo_core::register_action;

use crate::GitPlugin;
use crate::state::shared;

/// Toggle the inline diff overlay for every open buffer by flipping the global default.
pub struct ToggleInlineDiff;

impl KeydoAction for ToggleInlineDiff {
    const ID: &'static str = "keydo_git.toggle_inline_diff";
    const TITLE: &'static str = "Toggle Inline Diff";
    const DESCRIPTION: &'static str = "Show or hide the inline diff for every open buffer.";
    const CATEGORY: &'static str = "Git";
    type Params = ();
    type Target = PluginTarget<GitPlugin>;
}

register_action!(ToggleInlineDiff, toggle_inline_diff);

fn toggle_inline_diff(_payload: &(), _ctx: &mut CtxMut<'_, InWindow>) -> PluginActionResult {
    let shared = shared();
    let now = !shared.inline_visible.load(Ordering::Relaxed);
    shared.inline_visible.store(now, Ordering::Relaxed);
    Ok(PluginActionOutcome::Done)
}
