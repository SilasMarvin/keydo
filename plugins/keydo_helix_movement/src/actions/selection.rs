//! Selection manipulation actions.

use keydo_core::movement::Direction;

use super::count;
use super::editor_action;

editor_action!(
    ExpandLineSelection,
    "keydo_helix_movement.expand_line_selection",
    "Expand Line Selection",
    "Select the current line, then one more line each time.",
    "Selection",
    |editor, ctx| editor.extend_line_below(count(ctx.read_only()))
);

editor_action!(
    CollapseSelection,
    "keydo_helix_movement.collapse_selection",
    "Collapse Selection",
    "Collapse every selection to a cursor.",
    "Selection",
    |editor, _ctx| editor.collapse_selection()
);

editor_action!(
    ExtendToLineBounds,
    "keydo_helix_movement.extend_to_line_bounds",
    "Extend to Line Bounds",
    "Extend every selection to full line bounds.",
    "Selection",
    |editor, _ctx| editor.extend_to_line_bounds()
);

editor_action!(
    ShrinkToLineBounds,
    "keydo_helix_movement.shrink_to_line_bounds",
    "Shrink to Line Bounds",
    "Shrink every selection to the line boundaries inside it.",
    "Selection",
    |editor, _ctx| editor.shrink_to_line_bounds()
);

editor_action!(
    SelectAll,
    "keydo_helix_movement.select_all",
    "Select All",
    "Select the entire file.",
    "Selection",
    |editor, _ctx| editor.select_all()
);

editor_action!(
    FlipSelections,
    "keydo_helix_movement.flip_selections",
    "Flip Selections",
    "Swap the cursor and anchor of every selection.",
    "Selection",
    |editor, _ctx| editor.flip_selections()
);

editor_action!(
    EnsureSelectionsForward,
    "keydo_helix_movement.ensure_selections_forward",
    "Ensure Selections Forward",
    "Make every selection face forward.",
    "Selection",
    |editor, _ctx| editor.ensure_selections_forward()
);

editor_action!(
    TrimSelections,
    "keydo_helix_movement.trim_selections",
    "Trim Selections",
    "Trim surrounding whitespace from every selection.",
    "Selection",
    |editor, _ctx| editor.trim_selections()
);

editor_action!(
    AddSelectionOnNextLine,
    "keydo_helix_movement.add_selection_on_next_line",
    "Add Selection on Next Line",
    "Add a copy of every selection on the next line long enough for it, or on as many lines as \
     the count prefix.",
    "Selection",
    |editor, ctx| {
        let count = count(ctx.read_only());
        editor.copy_selection_on_line(Direction::Forward, count, &ctx.config().editor);
    }
);

editor_action!(
    AddSelectionOnPrevLine,
    "keydo_helix_movement.add_selection_on_prev_line",
    "Add Selection on Previous Line",
    "Add a copy of every selection on the previous line long enough for it, or on as many lines \
     as the count prefix.",
    "Selection",
    |editor, ctx| {
        let count = count(ctx.read_only());
        editor.copy_selection_on_line(Direction::Backward, count, &ctx.config().editor);
    }
);

editor_action!(
    KeepPrimarySelection,
    "keydo_helix_movement.keep_primary_selection",
    "Keep Primary Selection",
    "Keep only the primary selection.",
    "Selection",
    |editor, _ctx| editor.keep_primary_selection()
);

editor_action!(
    RemovePrimarySelection,
    "keydo_helix_movement.remove_primary_selection",
    "Remove Primary Selection",
    "Remove the primary selection.",
    "Selection",
    |editor, _ctx| editor.remove_primary_selection()
);

editor_action!(
    MergeSelections,
    "keydo_helix_movement.merge_selections",
    "Merge Selections",
    "Merge every selection into one.",
    "Selection",
    |editor, _ctx| editor.merge_selections()
);

editor_action!(
    MergeConsecutiveSelections,
    "keydo_helix_movement.merge_consecutive_selections",
    "Merge Consecutive Selections",
    "Merge selections that touch or overlap.",
    "Selection",
    |editor, _ctx| editor.merge_consecutive_selections()
);

editor_action!(
    SplitSelectionOnNewlines,
    "keydo_helix_movement.split_selection_on_newlines",
    "Split Selection on Newlines",
    "Split every selection into one selection per line.",
    "Selection",
    |editor, _ctx| editor.split_selection_on_newline()
);

editor_action!(
    RotateSelectionsForward,
    "keydo_helix_movement.rotate_selections_forward",
    "Rotate Selections Forward",
    "Make the next selection primary.",
    "Selection",
    |editor, _ctx| editor.rotate_selections(Direction::Forward)
);

editor_action!(
    RotateSelectionsBackward,
    "keydo_helix_movement.rotate_selections_backward",
    "Rotate Selections Backward",
    "Make the previous selection primary.",
    "Selection",
    |editor, _ctx| editor.rotate_selections(Direction::Backward)
);
