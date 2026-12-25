//! Insert mode's keys besides typing. Moving the cursor starts a new insert, as in Vim: what was
//! typed before undoes on its own.

use keydo_core::action::WidgetActionOutcome;
use keydo_core::movement::Direction;
use keydo_core::movement::Movement;
use keydo_core::selection::Range;
use keydo_core::tui::widget::editor::Editor;

use super::editor_action;
use crate::carets::with_text;
use crate::edit::session::delete_back;
use crate::edit::session::exit_insert;
use crate::edit::session::insert_register;
use crate::edit::session::interrupt_insert;
use crate::engine::EditorCtx;
use crate::motion::prev_word;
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

fn word_back(text: Text, pos: usize) -> usize {
    let line_start = text.line_start(text.line_of(pos));
    prev_word(text, pos, 1, false).map_or(line_start, |start| start.max(line_start))
}

fn read_register() -> WidgetActionOutcome<Editor> {
    WidgetActionOutcome::read_char(|editor: &mut Editor, name, ctx| {
        insert_register(editor, ctx, name);
        Ok(WidgetActionOutcome::done())
    })
}

editor_action!(
    ExitInsert,
    "exit_insert",
    "Exit Insert Mode",
    "Return to normal mode.",
    "Modes",
    |editor, ctx| exit_insert(editor, ctx)
);

editor_action!(
    InsertLeft,
    "insert_left",
    "Insert Left",
    "Go left a character while inserting.",
    "Movement",
    |editor, ctx| interrupt_insert(editor, ctx, |editor, _ctx| step(editor, |text, pos| {
        if text.is_line_start(pos) { pos } else { text.prev(pos) }
    }))
);

editor_action!(
    InsertRight,
    "insert_right",
    "Insert Right",
    "Go right a character while inserting.",
    "Movement",
    |editor, ctx| interrupt_insert(editor, ctx, |editor, _ctx| step(editor, |text, pos| {
        if text.is_line_end(pos) { pos } else { text.next(pos) }
    }))
);

editor_action!(
    InsertUp,
    "insert_up",
    "Insert Up",
    "Go up a line while inserting.",
    "Movement",
    |editor, ctx| interrupt_insert(editor, ctx, |editor, ctx| step_line(
        editor,
        ctx,
        Direction::Backward
    ))
);

editor_action!(
    InsertDown,
    "insert_down",
    "Insert Down",
    "Go down a line while inserting.",
    "Movement",
    |editor, ctx| interrupt_insert(editor, ctx, |editor, ctx| step_line(
        editor,
        ctx,
        Direction::Forward
    ))
);

editor_action!(
    InsertLineStart,
    "insert_line_start",
    "Insert Line Start",
    "Go to the start of the line while inserting.",
    "Movement",
    |editor, ctx| interrupt_insert(editor, ctx, |editor, _ctx| step(editor, |text, pos| text
        .line_start(text.line_of(pos))))
);

editor_action!(
    InsertLineEnd,
    "insert_line_end",
    "Insert Line End",
    "Go to the end of the line while inserting.",
    "Movement",
    |editor, ctx| interrupt_insert(editor, ctx, |editor, _ctx| step(editor, |text, pos| text
        .line_end(text.line_of(pos))))
);

editor_action!(
    DeleteWordBack,
    "delete_word_back",
    "Delete Word Back",
    "Delete the word before the cursor while inserting.",
    "Editing",
    |editor, ctx| delete_back(editor, ctx, word_back)
);

editor_action!(
    DeleteLineBack,
    "delete_line_back",
    "Delete Line Back",
    "Delete to the start of the line while inserting.",
    "Editing",
    |editor, ctx| delete_back(editor, ctx, |text, pos| text.line_start(text.line_of(pos)))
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
