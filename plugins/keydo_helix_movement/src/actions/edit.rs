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
    DeleteSelectionWithoutYanking,
    "keydo_helix_movement.delete_selection_without_yanking",
    "Delete Selection Without Yanking",
    "Delete the selected text, leaving the yank register untouched.",
    "Editing",
    |editor, ctx| {
        editor.delete_selection(ctx.runtime());
        exit_select_mode_if_active(ctx);
    }
);

editor_action!(
    JoinLines,
    "keydo_helix_movement.join_lines",
    "Join Lines",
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
    JoinLinesAndSelectSpaces,
    "keydo_helix_movement.join_lines_and_select_spaces",
    "Join Lines and Select Spaces",
    "Join lines as Join Lines does and select the spaces put between them.",
    "Editing",
    |editor, ctx| {
        let lines = count(ctx.read_only());
        if editor.join_selections(lines, true, &ctx.config().editor, ctx.runtime()) {
            exit_select_mode_if_active(ctx);
        }
    }
);
