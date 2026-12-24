//! Cursor movement actions: chars, words, lines, paragraphs, pages, and
//! gotos.

use keydo_core::movement::Movement;
use keydo_core::tui::widget::document::ViewAlign;

use super::count;
use super::editor_action;

editor_action!(
    MoveCharLeft,
    "keydo_helix_movement.move_char_left",
    "Move Character Left",
    "Move the cursor left by one character.",
    "Movement",
    |editor, ctx| editor.move_char_left(count(ctx.read_only()), Movement::Move)
);

editor_action!(
    MoveCharRight,
    "keydo_helix_movement.move_char_right",
    "Move Character Right",
    "Move the cursor right by one character.",
    "Movement",
    |editor, ctx| editor.move_char_right(count(ctx.read_only()), Movement::Move)
);

editor_action!(
    MoveLineUp,
    "keydo_helix_movement.move_line_up",
    "Move Line Up",
    "Move the cursor up by one logical line; soft-wrap-agnostic.",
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
    MoveLineDown,
    "keydo_helix_movement.move_line_down",
    "Move Line Down",
    "Move the cursor down by one logical line; soft-wrap-agnostic.",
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
    MoveVisualLineUp,
    "keydo_helix_movement.move_visual_line_up",
    "Move Visual Line Up",
    "Move the cursor up by one visual line; crosses soft-wrap boundaries and preserves the column across shorter lines.",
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
    MoveVisualLineDown,
    "keydo_helix_movement.move_visual_line_down",
    "Move Visual Line Down",
    "Move the cursor down by one visual line; crosses soft-wrap boundaries and preserves the column across shorter lines.",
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
    MoveNextWordStart,
    "keydo_helix_movement.move_next_word_start",
    "Move Next Word Start",
    "Select up to the start of the next word.",
    "Movement",
    |editor, ctx| editor.move_next_word_start(count(ctx.read_only()), Movement::Move)
);

editor_action!(
    MovePrevWordStart,
    "keydo_helix_movement.move_prev_word_start",
    "Move Previous Word Start",
    "Select back to the start of the previous word.",
    "Movement",
    |editor, ctx| editor.move_prev_word_start(count(ctx.read_only()), Movement::Move)
);

editor_action!(
    MoveNextWordEnd,
    "keydo_helix_movement.move_next_word_end",
    "Move Next Word End",
    "Select up to the end of the next word.",
    "Movement",
    |editor, ctx| editor.move_next_word_end(count(ctx.read_only()), Movement::Move)
);

editor_action!(
    MovePrevWordEnd,
    "keydo_helix_movement.move_prev_word_end",
    "Move Previous Word End",
    "Select back to the end of the previous word.",
    "Movement",
    |editor, ctx| editor.move_prev_word_end(count(ctx.read_only()), Movement::Move)
);

editor_action!(
    MoveNextLongWordStart,
    "keydo_helix_movement.move_next_long_word_start",
    "Move Next Long Word Start",
    "Select up to the start of the next whitespace-delimited word.",
    "Movement",
    |editor, ctx| editor.move_next_long_word_start(count(ctx.read_only()), Movement::Move)
);

editor_action!(
    MovePrevLongWordStart,
    "keydo_helix_movement.move_prev_long_word_start",
    "Move Previous Long Word Start",
    "Select back to the start of the previous whitespace-delimited word.",
    "Movement",
    |editor, ctx| editor.move_prev_long_word_start(count(ctx.read_only()), Movement::Move)
);

editor_action!(
    MoveNextLongWordEnd,
    "keydo_helix_movement.move_next_long_word_end",
    "Move Next Long Word End",
    "Select up to the end of the next whitespace-delimited word.",
    "Movement",
    |editor, ctx| editor.move_next_long_word_end(count(ctx.read_only()), Movement::Move)
);

editor_action!(
    MovePrevLongWordEnd,
    "keydo_helix_movement.move_prev_long_word_end",
    "Move Previous Long Word End",
    "Select back to the end of the previous whitespace-delimited word.",
    "Movement",
    |editor, ctx| editor.move_prev_long_word_end(count(ctx.read_only()), Movement::Move)
);

editor_action!(
    MoveNextParagraph,
    "keydo_helix_movement.move_next_paragraph",
    "Move Next Paragraph",
    "Select up to the start of the next paragraph.",
    "Movement",
    |editor, ctx| editor.move_next_paragraph(count(ctx.read_only()), Movement::Move)
);

editor_action!(
    MovePrevParagraph,
    "keydo_helix_movement.move_prev_paragraph",
    "Move Previous Paragraph",
    "Select back to the start of the previous paragraph.",
    "Movement",
    |editor, ctx| editor.move_prev_paragraph(count(ctx.read_only()), Movement::Move)
);

editor_action!(
    GotoLineStart,
    "keydo_helix_movement.goto_line_start",
    "Go to Line Start",
    "Move the cursor to the first column of the line.",
    "Movement",
    |editor, _ctx| editor.goto_line_start(Movement::Move)
);

editor_action!(
    GotoLineEnd,
    "keydo_helix_movement.goto_line_end",
    "Go to Line End",
    "Move the cursor to the last character of the line.",
    "Movement",
    |editor, _ctx| editor.goto_line_end(Movement::Move)
);

editor_action!(
    GotoLineEndNewline,
    "keydo_helix_movement.goto_line_end_newline",
    "Go to Line End (Newline)",
    "Move the cursor one past the last character of the line.",
    "Movement",
    |editor, _ctx| editor.goto_line_end_newline(Movement::Move)
);

editor_action!(
    GotoFirstNonWhitespace,
    "keydo_helix_movement.goto_first_nonwhitespace",
    "Go to First Non-Whitespace",
    "Move the cursor to the first non-whitespace character of the line.",
    "Movement",
    |editor, _ctx| editor.goto_first_nonwhitespace(Movement::Move)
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
            None => editor.goto_file_start(Movement::Move),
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
            editor.goto_last_line(Movement::Move)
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
            None => editor.goto_last_line(Movement::Move),
        })
    }
);

editor_action!(
    GotoColumn,
    "keydo_helix_movement.goto_column",
    "Go to Column",
    "Move the cursor to column <count> on its line.",
    "Movement",
    |editor, ctx| editor.goto_column(count(ctx.read_only()) as usize, Movement::Move)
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
    |editor, _ctx| editor.goto_matching_bracket(Movement::Move)
);
