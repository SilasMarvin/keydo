//! Insert mode's keys besides typing. Moving the cursor starts a new insert, as in Vim: what was
//! typed before undoes on its own.

use keydo_core::action::WidgetActionOutcome;
use keydo_core::movement::Direction;
use keydo_core::movement::Movement;
use keydo_core::selection::Range;
use keydo_core::tui::widget::editor::Editor;

use super::editor_action;
use super::internal_action;
use crate::carets::with_text;
use crate::edit::session::exit_insert;
use crate::edit::session::finish_insert;
use crate::edit::session::insert_register;
use crate::edit::session::line_back;
use crate::edit::session::move_in_insert;
use crate::edit::session::restart_insert;
use crate::edit::session::word_back;
use crate::engine::EditorCtx;
use crate::text::Text;

fn step(editor: &mut Editor, to: impl Fn(Text, usize) -> usize) {
    let selection = editor.document().selection().clone();
    let selection = with_text(editor, |text| {
        selection.transform(|range| Range::point(to(text.while_typing(), range.head)))
    });
    editor.set_selection(selection);
}

fn step_line(editor: &mut Editor, ctx: &mut EditorCtx<'_>, direction: Direction) {
    let Some(area) = ctx.area() else { return };
    let mode = Some(ctx.mode());
    let before = editor.document().selection().clone();
    match direction {
        Direction::Forward => {
            editor.move_line_down(1, Movement::Move, area, mode, ctx.in_window());
        }
        Direction::Backward => {
            editor.move_line_up(1, Movement::Move, area, mode, ctx.in_window());
        }
    }
    // The empty line a rope has after a final newline is not one of Vim's.
    let after = editor.document().selection().clone();
    let is_past_end = with_text(editor, |text| {
        let last = text.last_line();
        after.iter().any(|range| text.slice().char_to_line(range.head) > last)
    });
    if is_past_end {
        editor.set_selection(before);
    }
}

fn read_register() -> WidgetActionOutcome<Editor> {
    WidgetActionOutcome::read_char(|editor: &mut Editor, name, ctx| {
        insert_register(editor, ctx, name);
        Ok(WidgetActionOutcome::done())
    })
}

editor_action!(
    ExitInsertMode,
    "exit_insert_mode",
    "Exit Insert Mode",
    "Return to normal mode.",
    "Modes",
    |editor, ctx| exit_insert(editor, ctx)
);

editor_action!(
    MoveLeftInInsertMode,
    "move_left_in_insert_mode",
    "Move Left in Insert Mode",
    "Go left a character while inserting.",
    "Movement",
    |editor, ctx| move_in_insert(editor, ctx, |editor, _ctx| step(editor, |text, pos| {
        if text.is_line_start(pos) { pos } else { text.prev(pos) }
    }))
);

editor_action!(
    MoveRightInInsertMode,
    "move_right_in_insert_mode",
    "Move Right in Insert Mode",
    "Go right a character while inserting.",
    "Movement",
    |editor, ctx| move_in_insert(editor, ctx, |editor, _ctx| step(editor, |text, pos| {
        if text.is_line_end(pos) { pos } else { text.next(pos) }
    }))
);

editor_action!(
    MoveUpInInsertMode,
    "move_up_in_insert_mode",
    "Move Up in Insert Mode",
    "Go up a line while inserting.",
    "Movement",
    |editor, ctx| move_in_insert(editor, ctx, |editor, ctx| step_line(
        editor,
        ctx,
        Direction::Backward
    ))
);

editor_action!(
    MoveDownInInsertMode,
    "move_down_in_insert_mode",
    "Move Down in Insert Mode",
    "Go down a line while inserting.",
    "Movement",
    |editor, ctx| move_in_insert(editor, ctx, |editor, ctx| step_line(
        editor,
        ctx,
        Direction::Forward
    ))
);

editor_action!(
    GotoLineStartInInsertMode,
    "goto_line_start_in_insert_mode",
    "Go to Line Start in Insert Mode",
    "Go to the start of the line while inserting.",
    "Movement",
    |editor, ctx| {
        step(editor, |text, pos| text.line_start(text.line_of(pos)));
        restart_insert(editor, ctx);
    }
);

editor_action!(
    GotoLineEndInInsertMode,
    "goto_line_end_in_insert_mode",
    "Go to Line End in Insert Mode",
    "Go to the end of the line while inserting.",
    "Movement",
    |editor, ctx| {
        step(editor, |text, pos| text.line_end(text.line_of(pos)));
        restart_insert(editor, ctx);
    }
);

editor_action!(
    DeleteWordBack,
    "delete_word_back",
    "Delete Word Back",
    "Delete the word before the cursor while inserting.",
    "Editing",
    |editor, ctx| editor.delete_to(word_back, &ctx.config().editor, ctx.runtime())
);

editor_action!(
    DeleteLineBack,
    "delete_line_back",
    "Delete Line Back",
    "Delete to the start of the line while inserting.",
    "Editing",
    |editor, ctx| editor.delete_to(line_back, &ctx.config().editor, ctx.runtime())
);

editor_action!(
    InsertRegister,
    "insert_register",
    "Insert Register",
    "Insert the register the next key names.",
    "Clipboard",
    outcome | _editor,
    _ctx | read_register()
);

internal_action!(
    FinishInsert,
    "finish_insert",
    "Finish Insert",
    "Keep what was inserted, for the last change to be repeated.",
    "Modes",
    |editor, ctx| finish_insert(editor, ctx)
);
