//! Selection manipulation actions.

use keydo_core::config::EditorConfig;
use keydo_core::movement::Direction;
use keydo_core::selection::Range;
use keydo_core::selection::Selection;
use keydo_core::tui::widget::editor::Editor;
use ropey::RopeSlice;

use super::count;
use super::editor_action;
use crate::selection::collapse_selection;
use crate::selection::extend_line_below;
use crate::selection::extend_to_line_bounds;
use crate::selection::line_copy::copy_selection_on_line;
use crate::selection::shrink_to_line_bounds;
use crate::selection::split_on_newline;
use crate::selection::trim_selections;

/// Replaces every range with what `shape` makes of it.
fn reshape(editor: &mut Editor, shape: impl Fn(RopeSlice<'_>, Range) -> Range) {
    editor.transform_selection(|buffer, range| shape(buffer.rope().slice(..), range));
}

/// Replaces the selection with what `select` makes of all of it.
fn reselect(editor: &mut Editor, select: impl FnOnce(RopeSlice<'_>, Selection) -> Selection) {
    let selection = {
        let buffer = editor.document().buffer().read();
        select(buffer.rope().slice(..), editor.document().selection().clone())
    };
    editor.set_selection(selection);
}

/// Makes the next range in `direction` primary, going around at the ends.
fn rotate(editor: &mut Editor, direction: Direction) {
    reselect(editor, |_, mut selection| {
        let (index, len) = (selection.primary_index(), selection.len());
        selection.set_primary_index(match direction {
            Direction::Forward => (index + 1) % len,
            Direction::Backward => (index + len - 1) % len,
        });
        selection
    });
}

fn copy_on_line(editor: &mut Editor, direction: Direction, count: usize, config: &EditorConfig) {
    let tab_width = editor.document().buffer().read().indentation(config).tab_width().get().into();
    reselect(editor, |text, selection| {
        copy_selection_on_line(text, &selection, direction, count, tab_width)
    });
}

editor_action!(
    ExpandLineSelection,
    "keydo_helix_movement.expand_line_selection",
    "Expand Line Selection",
    "Select the current line, then one more line each time.",
    "Selection",
    |editor, ctx| {
        let count = count(ctx.read_only()).into();
        reshape(editor, |text, range| extend_line_below(text, range, count));
    }
);

editor_action!(
    CollapseSelection,
    "keydo_helix_movement.collapse_selection",
    "Collapse Selection",
    "Collapse every selection to a cursor.",
    "Selection",
    |editor, _ctx| reshape(editor, collapse_selection)
);

editor_action!(
    ExtendToLineBounds,
    "keydo_helix_movement.extend_to_line_bounds",
    "Extend to Line Bounds",
    "Extend every selection to full line bounds.",
    "Selection",
    |editor, _ctx| reshape(editor, extend_to_line_bounds)
);

editor_action!(
    ShrinkToLineBounds,
    "keydo_helix_movement.shrink_to_line_bounds",
    "Shrink to Line Bounds",
    "Shrink every selection to the line boundaries inside it.",
    "Selection",
    |editor, _ctx| reshape(editor, shrink_to_line_bounds)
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
    |editor, _ctx| reshape(editor, |_, range| range.flip())
);

editor_action!(
    EnsureSelectionsForward,
    "keydo_helix_movement.ensure_selections_forward",
    "Ensure Selections Forward",
    "Make every selection face forward.",
    "Selection",
    |editor, _ctx| {
        reshape(editor, |_, range| range.with_direction(Direction::Forward));
    }
);

editor_action!(
    TrimSelections,
    "keydo_helix_movement.trim_selections",
    "Trim Selections",
    "Trim surrounding whitespace from every selection.",
    "Selection",
    |editor, _ctx| reselect(editor, |text, selection| {
        // With nothing left, the primary cursor alone is.
        let cursor = || Range::point(selection.primary().cursor(text)).into();
        trim_selections(text, &selection).unwrap_or_else(cursor)
    })
);

editor_action!(
    AddSelectionOnNextLine,
    "keydo_helix_movement.add_selection_on_next_line",
    "Add Selection on Next Line",
    "Add a copy of every selection on the next line long enough for it, or on as many lines as \
     the count prefix.",
    "Selection",
    |editor, ctx| {
        let count = count(ctx.read_only()).into();
        copy_on_line(editor, Direction::Forward, count, &ctx.config().editor);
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
        let count = count(ctx.read_only()).into();
        copy_on_line(editor, Direction::Backward, count, &ctx.config().editor);
    }
);

editor_action!(
    KeepPrimarySelection,
    "keydo_helix_movement.keep_primary_selection",
    "Keep Primary Selection",
    "Keep only the primary selection.",
    "Selection",
    |editor, _ctx| reselect(editor, |_, selection| selection.into_single())
);

editor_action!(
    RemovePrimarySelection,
    "keydo_helix_movement.remove_primary_selection",
    "Remove Primary Selection",
    "Remove the primary selection.",
    "Selection",
    |editor, _ctx| reselect(editor, |_, selection| {
        let index = selection.primary_index();
        if selection.len() > 1 { selection.remove(index) } else { selection }
    })
);

editor_action!(
    MergeSelections,
    "keydo_helix_movement.merge_selections",
    "Merge Selections",
    "Merge every selection into one.",
    "Selection",
    |editor, _ctx| reselect(editor, |_, selection| selection.merge_ranges())
);

editor_action!(
    MergeConsecutiveSelections,
    "keydo_helix_movement.merge_consecutive_selections",
    "Merge Consecutive Selections",
    "Merge selections that touch or overlap.",
    "Selection",
    |editor, _ctx| {
        reselect(editor, |_, selection| selection.merge_consecutive_ranges());
    }
);

editor_action!(
    SplitSelectionOnNewlines,
    "keydo_helix_movement.split_selection_on_newlines",
    "Split Selection on Newlines",
    "Split every selection into one selection per line.",
    "Selection",
    |editor, _ctx| {
        reselect(editor, |text, selection| split_on_newline(text, &selection));
    }
);

editor_action!(
    RotateSelectionsForward,
    "keydo_helix_movement.rotate_selections_forward",
    "Rotate Selections Forward",
    "Make the next selection primary.",
    "Selection",
    |editor, _ctx| rotate(editor, Direction::Forward)
);

editor_action!(
    RotateSelectionsBackward,
    "keydo_helix_movement.rotate_selections_backward",
    "Rotate Selections Backward",
    "Make the previous selection primary.",
    "Selection",
    |editor, _ctx| rotate(editor, Direction::Backward)
);
