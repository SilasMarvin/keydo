//! Moving the cursor, and selecting from where it was.

use keydo_core::context::CtxMut;
use keydo_core::context::Of;
use keydo_core::movement::Direction;
use keydo_core::movement::Movement;
use keydo_core::movement::caret::CaretMotion;
use keydo_core::selection::Selection;
use keydo_core::tui::widget::editor::Editor;

use super::editor_action;

fn move_rows(
    editor: &mut Editor,
    ctx: &mut CtxMut<'_, Of<Editor>>,
    dir: Direction,
    behaviour: Movement,
    rows: Rows,
) {
    let Some(area) = ctx.area() else { return };
    let count = match rows {
        Rows::One => 1,
        Rows::Page => area.height.max(1),
    };
    let mode = Some(ctx.mode());
    editor.move_caret_vertically(dir, count, behaviour, area, mode, ctx.in_window());
}

#[derive(Clone, Copy)]
enum Rows {
    One,
    Page,
}

editor_action!(
    MoveLeft,
    "move_left",
    "Move Left",
    "Move the cursor one character left.",
    "Movement",
    |editor, _ctx| editor.move_caret(CaretMotion::Left, Movement::Move)
);

editor_action!(
    MoveRight,
    "move_right",
    "Move Right",
    "Move the cursor one character right.",
    "Movement",
    |editor, _ctx| editor.move_caret(CaretMotion::Right, Movement::Move)
);

editor_action!(
    MoveWordLeft,
    "move_word_left",
    "Move Word Left",
    "Move the cursor to the start of the word before it.",
    "Movement",
    |editor, _ctx| editor.move_caret(CaretMotion::WordLeft, Movement::Move)
);

editor_action!(
    MoveWordRight,
    "move_word_right",
    "Move Word Right",
    "Move the cursor to the end of the word after it.",
    "Movement",
    |editor, _ctx| editor.move_caret(CaretMotion::WordRight, Movement::Move)
);

editor_action!(
    MoveLineStart,
    "move_line_start",
    "Move Line Start",
    "Move the cursor to the first character on the line, or to its first column from there.",
    "Movement",
    |editor, _ctx| editor.move_caret(CaretMotion::LineStart, Movement::Move)
);

editor_action!(
    MoveLineEnd,
    "move_line_end",
    "Move Line End",
    "Move the cursor to the end of the line.",
    "Movement",
    |editor, _ctx| editor.move_caret(CaretMotion::LineEnd, Movement::Move)
);

editor_action!(
    MoveBufferStart,
    "move_buffer_start",
    "Move Buffer Start",
    "Move the cursor to the start of the buffer.",
    "Movement",
    |editor, _ctx| editor.move_caret(CaretMotion::BufferStart, Movement::Move)
);

editor_action!(
    MoveBufferEnd,
    "move_buffer_end",
    "Move Buffer End",
    "Move the cursor to the end of the buffer.",
    "Movement",
    |editor, _ctx| editor.move_caret(CaretMotion::BufferEnd, Movement::Move)
);

editor_action!(
    MoveUp,
    "move_up",
    "Move Up",
    "Move the cursor up one row.",
    "Movement",
    |editor, ctx| move_rows(editor, ctx, Direction::Backward, Movement::Move, Rows::One)
);

editor_action!(
    MoveDown,
    "move_down",
    "Move Down",
    "Move the cursor down one row.",
    "Movement",
    |editor, ctx| move_rows(editor, ctx, Direction::Forward, Movement::Move, Rows::One)
);

editor_action!(
    MovePageUp,
    "move_page_up",
    "Move Page Up",
    "Move the cursor up by the rows in view.",
    "Movement",
    |editor, ctx| move_rows(editor, ctx, Direction::Backward, Movement::Move, Rows::Page)
);

editor_action!(
    MovePageDown,
    "move_page_down",
    "Move Page Down",
    "Move the cursor down by the rows in view.",
    "Movement",
    |editor, ctx| move_rows(editor, ctx, Direction::Forward, Movement::Move, Rows::Page)
);

editor_action!(
    SelectLeft,
    "select_left",
    "Select Left",
    "Move the cursor one character left, selecting what it crosses.",
    "Movement",
    |editor, _ctx| editor.move_caret(CaretMotion::Left, Movement::Extend)
);

editor_action!(
    SelectRight,
    "select_right",
    "Select Right",
    "Move the cursor one character right, selecting what it crosses.",
    "Movement",
    |editor, _ctx| editor.move_caret(CaretMotion::Right, Movement::Extend)
);

editor_action!(
    SelectWordLeft,
    "select_word_left",
    "Select Word Left",
    "Move the cursor to the start of the word before it, selecting what it crosses.",
    "Movement",
    |editor, _ctx| editor.move_caret(CaretMotion::WordLeft, Movement::Extend)
);

editor_action!(
    SelectWordRight,
    "select_word_right",
    "Select Word Right",
    "Move the cursor to the end of the word after it, selecting what it crosses.",
    "Movement",
    |editor, _ctx| editor.move_caret(CaretMotion::WordRight, Movement::Extend)
);

editor_action!(
    SelectLineStart,
    "select_line_start",
    "Select Line Start",
    "Move the cursor to the first character on the line, or to its first column from there, selecting what it crosses.",
    "Movement",
    |editor, _ctx| editor.move_caret(CaretMotion::LineStart, Movement::Extend)
);

editor_action!(
    SelectLineEnd,
    "select_line_end",
    "Select Line End",
    "Move the cursor to the end of the line, selecting what it crosses.",
    "Movement",
    |editor, _ctx| editor.move_caret(CaretMotion::LineEnd, Movement::Extend)
);

editor_action!(
    SelectBufferStart,
    "select_buffer_start",
    "Select Buffer Start",
    "Move the cursor to the start of the buffer, selecting what it crosses.",
    "Movement",
    |editor, _ctx| editor.move_caret(CaretMotion::BufferStart, Movement::Extend)
);

editor_action!(
    SelectBufferEnd,
    "select_buffer_end",
    "Select Buffer End",
    "Move the cursor to the end of the buffer, selecting what it crosses.",
    "Movement",
    |editor, _ctx| editor.move_caret(CaretMotion::BufferEnd, Movement::Extend)
);

editor_action!(
    SelectUp,
    "select_up",
    "Select Up",
    "Move the cursor up one row, selecting what it crosses.",
    "Movement",
    |editor, ctx| move_rows(editor, ctx, Direction::Backward, Movement::Extend, Rows::One)
);

editor_action!(
    SelectDown,
    "select_down",
    "Select Down",
    "Move the cursor down one row, selecting what it crosses.",
    "Movement",
    |editor, ctx| move_rows(editor, ctx, Direction::Forward, Movement::Extend, Rows::One)
);

editor_action!(
    SelectPageUp,
    "select_page_up",
    "Select Page Up",
    "Move the cursor up by the rows in view, selecting what it crosses.",
    "Movement",
    |editor, ctx| move_rows(editor, ctx, Direction::Backward, Movement::Extend, Rows::Page)
);

editor_action!(
    SelectPageDown,
    "select_page_down",
    "Select Page Down",
    "Move the cursor down by the rows in view, selecting what it crosses.",
    "Movement",
    |editor, ctx| move_rows(editor, ctx, Direction::Forward, Movement::Extend, Rows::Page)
);

editor_action!(
    SelectAll,
    "select_all",
    "Select All",
    "Select the whole buffer.",
    "Movement",
    |editor, _ctx| editor.select_all()
);

editor_action!(
    ClearSelection,
    "clear_selection",
    "Clear Selection",
    "Select nothing, leaving one cursor where it is.",
    "Movement",
    |editor, _ctx| {
        let cursor = editor.document().selection().primary().head;
        editor.set_selection(Selection::point(cursor));
    }
);
