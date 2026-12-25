//! Moving the cursor, and selecting from where it was.

use keydo_core::context::CtxMut;
use keydo_core::context::Of;
use keydo_core::movement::Direction;
use keydo_core::movement::Movement;
use keydo_core::selection::Selection;
use keydo_core::tui::widget::editor::Editor;

use super::editor_action;
use crate::caret;
use crate::caret::CaretMotion;

fn move_carets(editor: &mut Editor, motion: CaretMotion, behaviour: Movement) {
    editor.transform_selection(|buffer, range| {
        caret::move_caret(buffer.rope().slice(..), range, motion, behaviour)
    });
}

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
        Rows::Page => area.height.max(1).into(),
    };
    let mode = Some(ctx.mode());
    let selection = {
        let laid = editor.document().laid(area, mode, ctx.in_window());
        let mut annotations = laid.layout().annotations();
        editor.document().selection().clone().transform(|range| {
            caret::move_caret_vertically(
                laid.text(),
                range,
                dir,
                count,
                behaviour,
                laid.layout().format(),
                &mut annotations,
            )
        })
    };
    editor.set_selection(selection);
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
    |editor, _ctx| move_carets(editor, CaretMotion::Left, Movement::Move)
);

editor_action!(
    MoveRight,
    "move_right",
    "Move Right",
    "Move the cursor one character right.",
    "Movement",
    |editor, _ctx| move_carets(editor, CaretMotion::Right, Movement::Move)
);

editor_action!(
    MoveWordLeft,
    "move_word_left",
    "Move Word Left",
    "Move the cursor to the start of the word before it.",
    "Movement",
    |editor, _ctx| move_carets(editor, CaretMotion::WordLeft, Movement::Move)
);

editor_action!(
    MoveWordRight,
    "move_word_right",
    "Move Word Right",
    "Move the cursor to the end of the word after it.",
    "Movement",
    |editor, _ctx| move_carets(editor, CaretMotion::WordRight, Movement::Move)
);

editor_action!(
    GotoLineStart,
    "goto_line_start",
    "Go to Line Start",
    "Move the cursor to the first character on the line, or to its first column from there.",
    "Movement",
    |editor, _ctx| move_carets(editor, CaretMotion::LineStart, Movement::Move)
);

editor_action!(
    GotoLineEnd,
    "goto_line_end",
    "Go to Line End",
    "Move the cursor to the end of the line.",
    "Movement",
    |editor, _ctx| move_carets(editor, CaretMotion::LineEnd, Movement::Move)
);

editor_action!(
    GotoBufferStart,
    "goto_buffer_start",
    "Go to Buffer Start",
    "Move the cursor to the start of the buffer.",
    "Movement",
    |editor, _ctx| move_carets(editor, CaretMotion::BufferStart, Movement::Move)
);

editor_action!(
    GotoBufferEnd,
    "goto_buffer_end",
    "Go to Buffer End",
    "Move the cursor to the end of the buffer.",
    "Movement",
    |editor, _ctx| move_carets(editor, CaretMotion::BufferEnd, Movement::Move)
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
    |editor, _ctx| move_carets(editor, CaretMotion::Left, Movement::Extend)
);

editor_action!(
    SelectRight,
    "select_right",
    "Select Right",
    "Move the cursor one character right, selecting what it crosses.",
    "Movement",
    |editor, _ctx| move_carets(editor, CaretMotion::Right, Movement::Extend)
);

editor_action!(
    SelectWordLeft,
    "select_word_left",
    "Select Word Left",
    "Move the cursor to the start of the word before it, selecting what it crosses.",
    "Movement",
    |editor, _ctx| move_carets(editor, CaretMotion::WordLeft, Movement::Extend)
);

editor_action!(
    SelectWordRight,
    "select_word_right",
    "Select Word Right",
    "Move the cursor to the end of the word after it, selecting what it crosses.",
    "Movement",
    |editor, _ctx| move_carets(editor, CaretMotion::WordRight, Movement::Extend)
);

editor_action!(
    SelectToLineStart,
    "select_to_line_start",
    "Select to Line Start",
    "Move the cursor to the first character on the line, or to its first column from there, selecting what it crosses.",
    "Movement",
    |editor, _ctx| move_carets(editor, CaretMotion::LineStart, Movement::Extend)
);

editor_action!(
    SelectToLineEnd,
    "select_to_line_end",
    "Select to Line End",
    "Move the cursor to the end of the line, selecting what it crosses.",
    "Movement",
    |editor, _ctx| move_carets(editor, CaretMotion::LineEnd, Movement::Extend)
);

editor_action!(
    SelectToBufferStart,
    "select_to_buffer_start",
    "Select to Buffer Start",
    "Move the cursor to the start of the buffer, selecting what it crosses.",
    "Movement",
    |editor, _ctx| move_carets(editor, CaretMotion::BufferStart, Movement::Extend)
);

editor_action!(
    SelectToBufferEnd,
    "select_to_buffer_end",
    "Select to Buffer End",
    "Move the cursor to the end of the buffer, selecting what it crosses.",
    "Movement",
    |editor, _ctx| move_carets(editor, CaretMotion::BufferEnd, Movement::Extend)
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
    "Selection",
    |editor, _ctx| editor.select_all()
);

editor_action!(
    ClearSelection,
    "clear_selection",
    "Clear Selection",
    "Select nothing, leaving one cursor where it is.",
    "Selection",
    |editor, _ctx| {
        let cursor = editor.document().selection().primary().head;
        editor.set_selection(Selection::point(cursor));
    }
);
