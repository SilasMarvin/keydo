//! Editing actions.

use keydo_clipboard::yank_into_register;

use super::count;
use super::editor_action;
use super::modes::exit_select_mode_if_active;

editor_action!(
    DeleteSelection,
    "keydo_helix_movement.delete_selection",
    "Delete Selection",
    "Delete the selected text into the yank register.",
    "Editing",
    |editor, ctx| {
        yank_into_register(editor, &mut ctx.global_mut());
        editor.delete_selection(ctx.runtime());
        exit_select_mode_if_active(ctx);
    }
);

editor_action!(
    DeleteSelectionNoYank,
    "keydo_helix_movement.delete_selection_no_yank",
    "Delete Selection Without Yanking",
    "Delete the selected text, leaving the yank register untouched.",
    "Editing",
    |editor, ctx| {
        editor.delete_selection(ctx.runtime());
        exit_select_mode_if_active(ctx);
    }
);

editor_action!(
    JoinSelections,
    "keydo_helix_movement.join_selections",
    "Join Selections",
    "Join the lines of each selection, or a one-line selection with the count prefix of lines \
     below, dropping indentation and repeated comment tokens.",
    "Editing",
    |editor, ctx| {
        let lines = count(ctx.read_only());
        if editor.join_selections(lines, false, &ctx.config().editor, ctx.runtime()) {
            exit_select_mode_if_active(ctx);
        }
    }
);

editor_action!(
    JoinSelectionsSpace,
    "keydo_helix_movement.join_selections_space",
    "Join Selections and Select Spaces",
    "Join lines as Join Selections does and select the spaces put between them.",
    "Editing",
    |editor, ctx| {
        let lines = count(ctx.read_only());
        if editor.join_selections(lines, true, &ctx.config().editor, ctx.runtime()) {
            exit_select_mode_if_active(ctx);
        }
    }
);
