//! Case-switching actions

use super::editor_action;
use super::modes::exit_select_mode_if_active;
use crate::edit::case::CaseTransform;
use crate::edit::change_case;

editor_action!(
    SwitchCase,
    "keydo_helix_movement.switch_case",
    "Switch Case",
    "Make each lowercase character selected uppercase and each uppercase one lowercase.",
    "Editing",
    |editor, ctx| {
        change_case(editor, CaseTransform::Toggle, ctx.runtime());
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
        change_case(editor, CaseTransform::Upper, ctx.runtime());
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
        change_case(editor, CaseTransform::Lower, ctx.runtime());
        exit_select_mode_if_active(ctx);
    }
);
