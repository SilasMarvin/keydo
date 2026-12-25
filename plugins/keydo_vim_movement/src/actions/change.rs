//! Changes that take no motion, and undoing and redoing them.

use keydo_core::action::WidgetActionOutcome;
use keydo_core::tui::widget::editor::Editor;

use super::editor_action;
use crate::change::Change;
use crate::change::ChangeKind;
use crate::change::InsertAt;
use crate::edit::repeat::make;
use crate::edit::repeat::repeat;
use crate::edit::undo::redo;
use crate::edit::undo::undo;
use crate::engine::EditorCtx;
use crate::engine::hold;
use crate::engine::resume;
use crate::engine::take_pending;

fn make_now(editor: &mut Editor, ctx: &mut EditorCtx<'_>, kind: ChangeKind) {
    let pending = take_pending(ctx);
    let (count, register) = (pending.count, pending.register);
    make(editor, ctx, Change { kind, count, register });
}

fn read_replacement(ctx: &mut EditorCtx<'_>) -> WidgetActionOutcome<Editor> {
    let held = hold(ctx);
    WidgetActionOutcome::read_char(move |editor: &mut Editor, ch, ctx| {
        resume(ctx, held);
        make_now(editor, ctx, ChangeKind::ReplaceChar(ch));
        Ok(WidgetActionOutcome::done())
    })
}

editor_action!(
    InsertBefore,
    "insert_before",
    "Insert Before",
    "Insert before the cursor.",
    "Modes",
    |editor, ctx| make_now(editor, ctx, ChangeKind::Insert(InsertAt::Cursor))
);

editor_action!(
    InsertAfter,
    "insert_after",
    "Insert After",
    "Insert after the cursor.",
    "Modes",
    |editor, ctx| make_now(editor, ctx, ChangeKind::Insert(InsertAt::AfterCursor))
);

editor_action!(
    InsertAtFirstNonBlank,
    "insert_at_first_non_blank",
    "Insert at First Non-Blank",
    "Insert before the first word of the line.",
    "Modes",
    |editor, ctx| make_now(editor, ctx, ChangeKind::Insert(InsertAt::FirstNonBlank))
);

editor_action!(
    InsertAtLineEnd,
    "insert_at_line_end",
    "Insert at Line End",
    "Insert at the end of the line.",
    "Modes",
    |editor, ctx| make_now(editor, ctx, ChangeKind::Insert(InsertAt::LineEnd))
);

editor_action!(
    OpenLineBelow,
    "open_line_below",
    "Open Line Below",
    "Insert on a new line below.",
    "Modes",
    |editor, ctx| make_now(editor, ctx, ChangeKind::Insert(InsertAt::NewLineBelow))
);

editor_action!(
    OpenLineAbove,
    "open_line_above",
    "Open Line Above",
    "Insert on a new line above.",
    "Modes",
    |editor, ctx| make_now(editor, ctx, ChangeKind::Insert(InsertAt::NewLineAbove))
);

editor_action!(
    PasteAfter,
    "paste_after",
    "Paste After",
    "Paste a register after the cursor, or below its line.",
    "Clipboard",
    |editor, ctx| make_now(editor, ctx, ChangeKind::Paste { before: false })
);

editor_action!(
    PasteBefore,
    "paste_before",
    "Paste Before",
    "Paste a register before the cursor, or above its line.",
    "Clipboard",
    |editor, ctx| make_now(editor, ctx, ChangeKind::Paste { before: true })
);

editor_action!(
    JoinLines,
    "join_lines",
    "Join Lines",
    "Join a count of lines, with a space between.",
    "Editing",
    |editor, ctx| make_now(editor, ctx, ChangeKind::Join { with_space: true })
);

editor_action!(
    JoinLinesAsIs,
    "join_lines_as_is",
    "Join Lines as Is",
    "Join a count of lines, changing no whitespace.",
    "Editing",
    |editor, ctx| make_now(editor, ctx, ChangeKind::Join { with_space: false })
);

editor_action!(
    SwitchCharCase,
    "switch_char_case",
    "Switch Character Case",
    "Switch the case of the character under the cursor and go right.",
    "Editing",
    |editor, ctx| make_now(editor, ctx, ChangeKind::ToggleChars)
);

editor_action!(
    AddToNumber,
    "add_to_number",
    "Add to Number",
    "Add a count to the number at or after the cursor.",
    "Editing",
    |editor, ctx| make_now(editor, ctx, ChangeKind::Add { negative: false })
);

editor_action!(
    SubtractFromNumber,
    "subtract_from_number",
    "Subtract from Number",
    "Subtract a count from the number at or after the cursor.",
    "Editing",
    |editor, ctx| make_now(editor, ctx, ChangeKind::Add { negative: true })
);

editor_action!(
    ReplaceChar,
    "replace_char",
    "Replace Character",
    "Replace the character under the cursor with the next key typed.",
    "Editing",
    outcome | _editor,
    ctx | read_replacement(ctx)
);

editor_action!(
    RepeatLastChange,
    "repeat_last_change",
    "Repeat Last Change",
    "Make the last change again, with what was typed after it.",
    "Editing",
    |editor, ctx| repeat(editor, ctx)
);

editor_action!(
    UndoChange,
    "undo_change",
    "Undo Change",
    "Undo the last change, with all it typed.",
    "Editing",
    |editor, ctx| undo(editor, ctx)
);

editor_action!(
    RedoChange,
    "redo_change",
    "Redo Change",
    "Redo the last change undone.",
    "Editing",
    |editor, ctx| redo(editor, ctx)
);
