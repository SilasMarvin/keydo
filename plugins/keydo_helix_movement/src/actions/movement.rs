//! Cursor movement actions: chars, words, lines, paragraphs, pages, and
//! gotos.

use keydo_core::movement::Movement;
use keydo_core::tui::widget::document::ViewAlign;

use super::count;
use super::editor_action;
use super::go_to;
use super::move_by_paragraph;
use super::move_counted;
use crate::last_motion::repeat_motion;
use crate::motion;
use crate::motion::paragraph;
use crate::motion::word;

editor_action!(
    MoveCharLeft,
    "keydo_helix_movement.move_char_left",
    "Move Character Left",
    "Move the cursor left by one character.",
    "Movement",
    |editor, ctx| move_counted(editor, ctx.read_only(), motion::move_char_left, Movement::Move)
);

editor_action!(
    MoveCharRight,
    "keydo_helix_movement.move_char_right",
    "Move Character Right",
    "Move the cursor right by one character.",
    "Movement",
    |editor, ctx| move_counted(editor, ctx.read_only(), motion::move_char_right, Movement::Move)
);

editor_action!(
    MoveUpLine,
    "keydo_helix_movement.move_up_line",
    "Move Up Line",
    "Move the cursor up by one line, counting a wrapped line once.",
    "Movement",
    |editor, ctx, area, mode| editor.move_line_up(
        count(ctx.read_only()),
        Movement::Move,
        area,
        mode,
        ctx.in_window()
    )
);

editor_action!(
    MoveDownLine,
    "keydo_helix_movement.move_down_line",
    "Move Down Line",
    "Move the cursor down by one line, counting a wrapped line once.",
    "Movement",
    |editor, ctx, area, mode| editor.move_line_down(
        count(ctx.read_only()),
        Movement::Move,
        area,
        mode,
        ctx.in_window()
    )
);

editor_action!(
    MoveUpVisualLine,
    "keydo_helix_movement.move_up_visual_line",
    "Move Up Visual Line",
    "Move the cursor up by one row, counting each row of a wrapped line.",
    "Movement",
    |editor, ctx, area, mode| editor.move_visual_line_up(
        count(ctx.read_only()),
        Movement::Move,
        area,
        mode,
        ctx.in_window()
    )
);

editor_action!(
    MoveDownVisualLine,
    "keydo_helix_movement.move_down_visual_line",
    "Move Down Visual Line",
    "Move the cursor down by one row, counting each row of a wrapped line.",
    "Movement",
    |editor, ctx, area, mode| editor.move_visual_line_down(
        count(ctx.read_only()),
        Movement::Move,
        area,
        mode,
        ctx.in_window()
    )
);

editor_action!(
    MoveToNextWordStart,
    "keydo_helix_movement.move_to_next_word_start",
    "Move to Next Word Start",
    "Select up to the start of the next word.",
    "Movement",
    |editor, ctx| move_counted(editor, ctx.read_only(), word::move_next_word_start, Movement::Move)
);

editor_action!(
    MoveToPrevWordStart,
    "keydo_helix_movement.move_to_prev_word_start",
    "Move to Previous Word Start",
    "Select back to the start of the previous word.",
    "Movement",
    |editor, ctx| move_counted(editor, ctx.read_only(), word::move_prev_word_start, Movement::Move)
);

editor_action!(
    MoveToNextWordEnd,
    "keydo_helix_movement.move_to_next_word_end",
    "Move to Next Word End",
    "Select up to the end of the next word.",
    "Movement",
    |editor, ctx| move_counted(editor, ctx.read_only(), word::move_next_word_end, Movement::Move)
);

editor_action!(
    MoveToPrevWordEnd,
    "keydo_helix_movement.move_to_prev_word_end",
    "Move to Previous Word End",
    "Select back to the end of the previous word.",
    "Movement",
    |editor, ctx| move_counted(editor, ctx.read_only(), word::move_prev_word_end, Movement::Move)
);

editor_action!(
    MoveToNextLongWordStart,
    "keydo_helix_movement.move_to_next_long_word_start",
    "Move to Next Long Word Start",
    "Select up to the start of the next whitespace-delimited word.",
    "Movement",
    |editor, ctx| move_counted(
        editor,
        ctx.read_only(),
        word::move_next_long_word_start,
        Movement::Move
    )
);

editor_action!(
    MoveToPrevLongWordStart,
    "keydo_helix_movement.move_to_prev_long_word_start",
    "Move to Previous Long Word Start",
    "Select back to the start of the previous whitespace-delimited word.",
    "Movement",
    |editor, ctx| move_counted(
        editor,
        ctx.read_only(),
        word::move_prev_long_word_start,
        Movement::Move
    )
);

editor_action!(
    MoveToNextLongWordEnd,
    "keydo_helix_movement.move_to_next_long_word_end",
    "Move to Next Long Word End",
    "Select up to the end of the next whitespace-delimited word.",
    "Movement",
    |editor, ctx| move_counted(
        editor,
        ctx.read_only(),
        word::move_next_long_word_end,
        Movement::Move
    )
);

editor_action!(
    MoveToPrevLongWordEnd,
    "keydo_helix_movement.move_to_prev_long_word_end",
    "Move to Previous Long Word End",
    "Select back to the end of the previous whitespace-delimited word.",
    "Movement",
    |editor, ctx| move_counted(
        editor,
        ctx.read_only(),
        word::move_prev_long_word_end,
        Movement::Move
    )
);

editor_action!(
    MoveToNextParagraph,
    "keydo_helix_movement.move_to_next_paragraph",
    "Move to Next Paragraph",
    "Select up to the start of the next paragraph.",
    "Movement",
    |editor, ctx| move_by_paragraph(editor, ctx, paragraph::move_next_paragraph, Movement::Move)
);

editor_action!(
    MoveToPrevParagraph,
    "keydo_helix_movement.move_to_prev_paragraph",
    "Move to Previous Paragraph",
    "Select back to the start of the previous paragraph.",
    "Movement",
    |editor, ctx| move_by_paragraph(editor, ctx, paragraph::move_prev_paragraph, Movement::Move)
);

editor_action!(
    RepeatLastMotion,
    "keydo_helix_movement.repeat_last_motion",
    "Repeat Last Motion",
    "Make the last find, paragraph, syntax or text object motion again, the count prefix times.",
    "Movement",
    |editor, ctx| {
        let times = count(ctx.read_only());
        repeat_motion(editor, ctx, times)
    }
);

editor_action!(
    GotoLineStart,
    "keydo_helix_movement.goto_line_start",
    "Go to Line Start",
    "Move the cursor to the first column of the line.",
    "Movement",
    |editor, _ctx| go_to(editor, motion::goto_line_start, Movement::Move)
);

editor_action!(
    GotoLineEnd,
    "keydo_helix_movement.goto_line_end",
    "Go to Line End",
    "Move the cursor to the last character of the line.",
    "Movement",
    |editor, _ctx| go_to(editor, motion::goto_line_end, Movement::Move)
);

editor_action!(
    GotoLineBreak,
    "keydo_helix_movement.goto_line_break",
    "Go to Line Break",
    "Move the cursor one past the last character of the line.",
    "Movement",
    |editor, _ctx| go_to(editor, motion::goto_line_end_newline, Movement::Move)
);

editor_action!(
    GotoFirstNonWhitespace,
    "keydo_helix_movement.goto_first_non_whitespace",
    "Go to First Non-Whitespace",
    "Move the cursor to the first non-whitespace character of the line.",
    "Movement",
    |editor, _ctx| go_to(editor, motion::goto_first_nonwhitespace, Movement::Move)
);

editor_action!(
    GotoFileStart,
    "keydo_helix_movement.goto_file_start",
    "Go to File Start",
    "Move the cursor to the beginning of the file, or to line <count>.",
    "Movement",
    |editor, ctx| {
        let count = ctx.pending_keys().count;
        keydo_jump_list::jump(&mut ctx.in_window_mut(), editor, |editor| match count {
            Some(line) => editor.goto_line(line.get(), Movement::Move),
            None => go_to(editor, motion::goto_file_start, Movement::Move),
        })
    }
);

editor_action!(
    GotoLastLine,
    "keydo_helix_movement.goto_last_line",
    "Go to Last Line",
    "Move the cursor to the last line of the file.",
    "Movement",
    |editor, ctx| {
        keydo_jump_list::jump(&mut ctx.in_window_mut(), editor, |editor| {
            go_to(editor, motion::goto_last_line, Movement::Move)
        })
    }
);

editor_action!(
    GotoLastEdit,
    "keydo_helix_movement.goto_last_edit",
    "Go to Last Edit",
    "Move the cursor to where this buffer was last edited.",
    "Movement",
    |editor, ctx| { super::goto_last_edit(editor, ctx, false) }
);

editor_action!(
    GotoLine,
    "keydo_helix_movement.goto_line",
    "Go to Line",
    "Move the cursor to line <count>, or to the last line without a count.",
    "Movement",
    |editor, ctx| {
        let count = ctx.pending_keys().count;
        keydo_jump_list::jump(&mut ctx.in_window_mut(), editor, |editor| match count {
            Some(line) => editor.goto_line(line.get(), Movement::Move),
            None => go_to(editor, motion::goto_last_line, Movement::Move),
        })
    }
);

editor_action!(
    GotoColumn,
    "keydo_helix_movement.goto_column",
    "Go to Column",
    "Move the cursor to column <count> on its line.",
    "Movement",
    |editor, ctx| move_counted(editor, ctx.read_only(), motion::goto_column, Movement::Move)
);

editor_action!(
    MoveHalfPageUp,
    "keydo_helix_movement.move_half_page_up",
    "Move Half Page Up",
    "Move the cursor up by half of the viewport height.",
    "Movement",
    |editor, ctx, area, mode| editor.move_half_page_up(Movement::Move, area, mode, ctx.in_window())
);

editor_action!(
    MoveHalfPageDown,
    "keydo_helix_movement.move_half_page_down",
    "Move Half Page Down",
    "Move the cursor down by half of the viewport height.",
    "Movement",
    |editor, ctx, area, mode| editor.move_half_page_down(
        Movement::Move,
        area,
        mode,
        ctx.in_window()
    )
);

editor_action!(
    MovePageUp,
    "keydo_helix_movement.move_page_up",
    "Move Page Up",
    "Move the cursor up by the viewport height.",
    "Movement",
    |editor, ctx, area, mode| editor.move_page_up(Movement::Move, area, mode, ctx.in_window())
);

editor_action!(
    MovePageDown,
    "keydo_helix_movement.move_page_down",
    "Move Page Down",
    "Move the cursor down by the viewport height.",
    "Movement",
    |editor, ctx, area, mode| editor.move_page_down(Movement::Move, area, mode, ctx.in_window())
);

editor_action!(
    GotoWindowTop,
    "keydo_helix_movement.goto_window_top",
    "Go to Window Top",
    "Move the cursor to the top of the viewport.",
    "Movement",
    |editor, ctx, area, mode| editor.goto_window(
        ViewAlign::Top,
        Movement::Move,
        area,
        mode,
        ctx.in_window()
    )
);

editor_action!(
    GotoWindowCenter,
    "keydo_helix_movement.goto_window_center",
    "Go to Window Center",
    "Move the cursor to the middle of the viewport.",
    "Movement",
    |editor, ctx, area, mode| editor.goto_window(
        ViewAlign::Center,
        Movement::Move,
        area,
        mode,
        ctx.in_window()
    )
);

editor_action!(
    GotoWindowBottom,
    "keydo_helix_movement.goto_window_bottom",
    "Go to Window Bottom",
    "Move the cursor to the bottom of the viewport.",
    "Movement",
    |editor, ctx, area, mode| editor.goto_window(
        ViewAlign::Bottom,
        Movement::Move,
        area,
        mode,
        ctx.in_window()
    )
);

editor_action!(
    GotoMatchingBracket,
    "keydo_helix_movement.goto_matching_bracket",
    "Go to Matching Bracket",
    "Move the cursor to the bracket matching the one under it.",
    "Movement",
    |editor, _ctx| editor.transform_selection(|buffer, range| {
        let text = buffer.rope().slice(..);
        motion::goto_matching_bracket(text, buffer.syntax(), range, Movement::Move)
    })
);
