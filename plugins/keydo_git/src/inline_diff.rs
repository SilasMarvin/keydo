//! Whether the inline diff is shown. It is one setting for every buffer ([`GitShared`]), since a
//! plugin action can't reach a specific editor's per-view state; the decoration provider reads it
//! per frame.
//!
//! [`GitShared`]: crate::state::GitShared

use keydo_core::action::Action;
use keydo_core::action::PluginTarget;
use keydo_core::action::Switch;
use keydo_core::context::CtxMut;
use keydo_core::context::InWindow;
use keydo_core::register_action;

use crate::GitPlugin;
use crate::state::switch_flag;

/// Shows or hides the inline diff in every open buffer.
pub struct ToggleInlineDiff;

impl Action for ToggleInlineDiff {
    const ID: &'static str = "keydo_git.toggle_inline_diff";
    const TITLE: &'static str = "Toggle Inline Diff";
    const DESCRIPTION: &'static str = "Show the inline diff in every open buffer.";
    const CATEGORY: &'static str = "Git";
    type Params = Switch;
    type Target = PluginTarget<GitPlugin>;
}

register_action!(ToggleInlineDiff, toggle_inline_diff);

fn toggle_inline_diff(
    git: &mut GitPlugin,
    switch: &Switch,
    _ctx: &mut CtxMut<'_, InWindow>,
) -> anyhow::Result<()> {
    switch_flag(&git.shared.inline_visible, *switch);
    Ok(())
}
