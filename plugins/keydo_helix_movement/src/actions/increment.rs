//! Increment / decrement edit on the selected integer literal.
//!
//! The action reads the count prefix from the firing snapshot, signs it
//! for the chosen direction, and calls [`increment_number`].
//! Select mode is only exited when the transaction was actually applied
//! (at least one range contained a parseable literal); otherwise the
//! buffer is untouched and the mode stays put.

use keydo_core::action::Action;
use keydo_core::action::WidgetActionOutcome;
use keydo_core::action::WidgetTarget;
use keydo_core::context::CtxMut;
use keydo_core::context::Of;
use keydo_core::register_action;
use keydo_core::tui::widget::editor::Editor;

use super::count;
use super::modes::exit_select_mode_if_active;
use crate::edit::increment_number;

/// Add the count prefix to the integer in every selected range.
pub struct IncrementNumber;

impl Action for IncrementNumber {
    const ID: &'static str = "keydo_helix_movement.increment_number";
    const TITLE: &'static str = "Increment Number";
    const DESCRIPTION: &'static str =
        "Add the count prefix to the integer in every selected range.";
    const CATEGORY: &'static str = "Editing";
    type Params = ();
    type Target = WidgetTarget<Editor>;
}

fn increment_handler(
    editor: &mut Editor,
    _params: &(),
    ctx: &mut CtxMut<'_, Of<Editor>>,
) -> anyhow::Result<WidgetActionOutcome<Editor>> {
    let amount = count(ctx.read_only()) as i64;
    if increment_number(editor, amount, ctx.runtime()) {
        exit_select_mode_if_active(ctx);
    }
    Ok(WidgetActionOutcome::done())
}

register_action!(IncrementNumber, in *, increment_handler);

/// Subtract the count prefix from the integer in every selected range.
pub struct DecrementNumber;

impl Action for DecrementNumber {
    const ID: &'static str = "keydo_helix_movement.decrement_number";
    const TITLE: &'static str = "Decrement Number";
    const DESCRIPTION: &'static str =
        "Subtract the count prefix from the integer in every selected range.";
    const CATEGORY: &'static str = "Editing";
    type Params = ();
    type Target = WidgetTarget<Editor>;
}

fn decrement_handler(
    editor: &mut Editor,
    _params: &(),
    ctx: &mut CtxMut<'_, Of<Editor>>,
) -> anyhow::Result<WidgetActionOutcome<Editor>> {
    let amount = -(count(ctx.read_only()) as i64);
    if increment_number(editor, amount, ctx.runtime()) {
        exit_select_mode_if_active(ctx);
    }
    Ok(WidgetActionOutcome::done())
}

register_action!(DecrementNumber, in *, decrement_handler);
