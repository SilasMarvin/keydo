//! Case-switching actions

use keydo_core::movement::case::CaseTransform;

use super::editor_action;
use super::modes::exit_select_mode_if_active;

editor_action!(
    SwitchCase,
    "keydo_helix_movement.switch_case",
    "Switch Case",
    "Make each lowercase character selected uppercase and each uppercase one lowercase.",
    "Editing",
    |editor, ctx| {
        editor.change_case(CaseTransform::Toggle, ctx.runtime());
        exit_select_mode_if_active(ctx);
    }
);

editor_action!(
    SwitchToUppercase,
    "keydo_helix_movement.switch_to_uppercase",
    "Switch to Uppercase",
    "Make the selected text uppercase.",
    "Editing",
    |editor, ctx| {
        editor.change_case(CaseTransform::Upper, ctx.runtime());
        exit_select_mode_if_active(ctx);
    }
);

editor_action!(
    SwitchToLowercase,
    "keydo_helix_movement.switch_to_lowercase",
    "Switch to Lowercase",
    "Make the selected text lowercase.",
    "Editing",
    |editor, ctx| {
        editor.change_case(CaseTransform::Lower, ctx.runtime());
        exit_select_mode_if_active(ctx);
    }
);
