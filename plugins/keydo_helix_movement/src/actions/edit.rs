//! Editing actions.

use keydo_core::context::ExecutionContext;

use super::editor_action;
use super::modes::exit_select_mode_if_active;

editor_action!(
    DeleteSelection,
    "keydo_helix_movement.delete_selection",
    "Delete Selection",
    "Delete the selected text.",
    "Editing",
    |editor, ctx| {
        editor.delete_selection(ctx.runtime());
        // Like helix, deleting the selection leaves select mode.
        exit_select_mode_if_active(ctx)?;
    }
);
