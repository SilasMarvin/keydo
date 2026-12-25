//! Visual modes, and what only they do.

use keydo_core::action::WidgetActionOutcome;
use keydo_core::tui::widget::editor::Editor;

use super::editor_action;
use crate::carets::Shape;
use crate::change::VisualCommand;
use crate::engine::EditorCtx;
use crate::engine::OfBlock;
use crate::engine::hold;
use crate::engine::operator;
use crate::engine::operator_on_lines;
use crate::engine::resume;
use crate::operator::Operator;
use crate::visual::change_selection;
use crate::visual::exit_visual;
use crate::visual::reselect;
use crate::visual::swap_ends;
use crate::visual::swap_sides;
use crate::visual::visual;

fn read_replacement(ctx: &mut EditorCtx<'_>) -> WidgetActionOutcome<Editor> {
    let held = hold(ctx);
    WidgetActionOutcome::read_char(move |editor: &mut Editor, ch, ctx| {
        resume(ctx, held);
        operator(editor, ctx, Operator::Replace(ch));
        Ok(WidgetActionOutcome::done())
    })
}

editor_action!(
    EnterVisualMode,
    "enter_visual_mode",
    "Enter Visual Mode",
    "Select characters, or go back to normal mode when already doing so.",
    "Modes",
    |editor, ctx| visual(editor, ctx, Shape::Chars)
);

editor_action!(
    EnterVisualLineMode,
    "enter_visual_line_mode",
    "Enter Visual Line Mode",
    "Select lines, or go back to normal mode when already doing so.",
    "Modes",
    |editor, ctx| visual(editor, ctx, Shape::Lines)
);

editor_action!(
    EnterVisualBlockMode,
    "enter_visual_block_mode",
    "Enter Visual Block Mode",
    "Select a block, or go back to normal mode when already doing so.",
    "Modes",
    |editor, ctx| visual(editor, ctx, Shape::Block)
);

editor_action!(
    ExitVisualMode,
    "exit_visual_mode",
    "Exit Visual Mode",
    "Go back to normal mode, leaving the cursor where it is.",
    "Modes",
    |editor, ctx| exit_visual(editor, ctx)
);

editor_action!(
    Reselect,
    "reselect",
    "Reselect",
    "Select what was last selected in visual mode.",
    "Modes",
    |editor, ctx| reselect(editor, ctx)
);

editor_action!(
    SwapEnds,
    "swap_ends",
    "Swap Ends",
    "Move the other end of the selection.",
    "Selection",
    |editor, ctx| swap_ends(editor, ctx)
);

editor_action!(
    SwapSides,
    "swap_sides",
    "Swap Sides",
    "Move the other side of the block, or the other end of another selection.",
    "Selection",
    |editor, ctx| swap_sides(editor, ctx)
);

editor_action!(
    InsertBeforeBlock,
    "insert_before_block",
    "Insert Before Block",
    "Insert before the block, on all of its lines.",
    "Editing",
    |editor, ctx| change_selection(editor, ctx, VisualCommand::Insert { append: false })
);

editor_action!(
    InsertAfterBlock,
    "insert_after_block",
    "Insert After Block",
    "Insert after the block, on all of its lines.",
    "Editing",
    |editor, ctx| change_selection(editor, ctx, VisualCommand::Insert { append: true })
);

editor_action!(
    ReplaceSelection,
    "replace_selection",
    "Replace Selection",
    "Replace every selected character with the next key typed.",
    "Editing",
    outcome | _editor,
    ctx | read_replacement(ctx)
);

editor_action!(
    PasteOverSelection,
    "paste_over_selection",
    "Paste Over Selection",
    "Replace the selection with a register, yanking what was selected.",
    "Clipboard",
    |editor, ctx| change_selection(editor, ctx, VisualCommand::Paste { keeps: false })
);

editor_action!(
    PasteOverSelectionWithoutYanking,
    "paste_over_selection_without_yanking",
    "Paste Over Selection Without Yanking",
    "Replace the selection with a register, yanking nothing.",
    "Clipboard",
    |editor, ctx| change_selection(editor, ctx, VisualCommand::Paste { keeps: true })
);

editor_action!(
    JoinSelection,
    "join_selection",
    "Join Selection",
    "Join the selected lines, with a space between.",
    "Editing",
    |editor, ctx| change_selection(editor, ctx, VisualCommand::Join { with_space: true })
);

editor_action!(
    JoinSelectionAsIs,
    "join_selection_as_is",
    "Join Selection as Is",
    "Join the selected lines, changing no whitespace.",
    "Editing",
    |editor, ctx| change_selection(editor, ctx, VisualCommand::Join { with_space: false })
);

editor_action!(
    DeleteLines,
    "delete_lines",
    "Delete Lines",
    "Delete the selected lines, or from a block to the ends of its lines.",
    "Editing",
    |editor, ctx| operator_on_lines(editor, ctx, Operator::Delete, OfBlock::ToLineEnds)
);

editor_action!(
    DeleteLinesOrBlock,
    "delete_lines_or_block",
    "Delete Lines or Block",
    "Delete the selected lines, or the block.",
    "Editing",
    |editor, ctx| operator_on_lines(editor, ctx, Operator::Delete, OfBlock::Block)
);

editor_action!(
    ChangeLines,
    "change_lines",
    "Change Lines",
    "Empty the selected lines, or from a block to the ends of its lines, and insert.",
    "Editing",
    |editor, ctx| operator_on_lines(editor, ctx, Operator::Change, OfBlock::ToLineEnds)
);

editor_action!(
    SubstituteLines,
    "substitute_lines",
    "Substitute Lines",
    "Empty the selected lines and insert.",
    "Editing",
    |editor, ctx| operator_on_lines(editor, ctx, Operator::Change, OfBlock::Lines)
);

editor_action!(
    YankLines,
    "yank_lines",
    "Yank Lines",
    "Yank the selected lines, or the block.",
    "Clipboard",
    |editor, ctx| operator_on_lines(editor, ctx, Operator::Yank, OfBlock::Block)
);
