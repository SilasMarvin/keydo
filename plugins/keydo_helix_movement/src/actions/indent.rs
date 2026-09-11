//! Indent / unindent edit (`>` / `<`).
//!
//! The action reads the count prefix from the firing snapshot and calls
//! the matching editor method. Both exit select mode after applying.

use keydo_core::action::KeydoAction;
use keydo_core::action::WidgetActionOutcome;
use keydo_core::action::WidgetActionResult;
use keydo_core::action::WidgetTarget;
use keydo_core::register_widget_action_in;
use keydo_core::tui::widget::WidgetId;
use keydo_core::tui::widget::editor::Editor;

use super::count;
use super::modes::exit_select_mode_if_active;

/// Indent every selected line by the count prefix.
pub struct IndentSelection;

impl KeydoAction for IndentSelection {
    const ID: &'static str = "keydo_helix_movement.indent";
    const TITLE: &'static str = "Indent Selection";
    const DESCRIPTION: &'static str =
        "Indent every line touched by the selection by the count prefix.";
    const CATEGORY: &'static str = "Editing";
    type Params = ();
    type Target = WidgetTarget<Editor>;
}

fn indent_handler(
    editor: &mut Editor,
    _id: WidgetId,
    _params: &(),
    ctx: &mut dyn keydo_core::context::ExecutionContext,
) -> WidgetActionResult<Editor> {
    let amount = count(ctx);
    if editor.indent(amount, &ctx.config().editor, ctx.runtime()) {
        exit_select_mode_if_active(ctx)?;
    }
    Ok(WidgetActionOutcome::Done)
}

register_widget_action_in!(IndentSelection, *, indent_handler);

/// Unindent every selected line by the count prefix.
pub struct UnindentSelection;

impl KeydoAction for UnindentSelection {
    const ID: &'static str = "keydo_helix_movement.unindent";
    const TITLE: &'static str = "Unindent Selection";
    const DESCRIPTION: &'static str =
        "Remove up to the count prefix indent levels from every selected line.";
    const CATEGORY: &'static str = "Editing";
    type Params = ();
    type Target = WidgetTarget<Editor>;
}

fn unindent_handler(
    editor: &mut Editor,
    _id: WidgetId,
    _params: &(),
    ctx: &mut dyn keydo_core::context::ExecutionContext,
) -> WidgetActionResult<Editor> {
    let amount = count(ctx);
    if editor.unindent(amount, &ctx.config().editor, ctx.runtime()) {
        exit_select_mode_if_active(ctx)?;
    }
    Ok(WidgetActionOutcome::Done)
}

register_widget_action_in!(UnindentSelection, *, unindent_handler);
