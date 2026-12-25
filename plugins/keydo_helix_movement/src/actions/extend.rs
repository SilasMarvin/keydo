//! Extend-flavored actions for select mode: identical motions to the ones
//! in [`super::movement`] and [`super::view`], but the anchor stays put.

use keydo_core::movement::Direction;
use keydo_core::movement::Movement;
use keydo_core::tui::widget::document::ViewAlign;

use super::count;
use super::editor_action;
use super::go_to;
use super::move_counted;
use crate::motion;
use crate::motion::paragraph;
use crate::motion::word;

editor_action!(
    ExtendCharLeft,
    "keydo_helix_movement.extend_char_left",
    "Extend Character Left",
    "Extend the selection left by one character.",
    "Movement",
    |editor, ctx| move_counted(editor, ctx.read_only(), motion::move_char_left, Movement::Extend)
);

editor_action!(
    ExtendCharRight,
    "keydo_helix_movement.extend_char_right",
    "Extend Character Right",
    "Extend the selection right by one character.",
    "Movement",
    |editor, ctx| move_counted(editor, ctx.read_only(), motion::move_char_right, Movement::Extend)
);

editor_action!(
    ExtendUpLine,
    "keydo_helix_movement.extend_up_line",
    "Extend Up Line",
    "Extend the selection up by one line, counting a wrapped line once.",
    "Movement",
    |editor, ctx, area, mode| editor.move_line_up(
        count(ctx.read_only()),
        Movement::Extend,
        area,
        mode,
        ctx.in_window()
    )
);

editor_action!(
    ExtendDownLine,
    "keydo_helix_movement.extend_down_line",
    "Extend Down Line",
    "Extend the selection down by one line, counting a wrapped line once.",
    "Movement",
    |editor, ctx, area, mode| editor.move_line_down(
        count(ctx.read_only()),
        Movement::Extend,
        area,
        mode,
        ctx.in_window()
    )
);

editor_action!(
    ExtendUpVisualLine,
    "keydo_helix_movement.extend_up_visual_line",
    "Extend Up Visual Line",
    "Extend the selection up by one row, counting each row of a wrapped line.",
    "Movement",
    |editor, ctx, area, mode| editor.move_visual_line_up(
        count(ctx.read_only()),
        Movement::Extend,
        area,
        mode,
        ctx.in_window()
    )
);

editor_action!(
    ExtendDownVisualLine,
    "keydo_helix_movement.extend_down_visual_line",
    "Extend Down Visual Line",
    "Extend the selection down by one row, counting each row of a wrapped line.",
    "Movement",
    |editor, ctx, area, mode| editor.move_visual_line_down(
        count(ctx.read_only()),
        Movement::Extend,
        area,
        mode,
        ctx.in_window()
    )
);

editor_action!(
    ExtendToNextWordStart,
    "keydo_helix_movement.extend_to_next_word_start",
    "Extend to Next Word Start",
    "Extend the selection to the start of the next word.",
    "Movement",
    |editor, ctx| move_counted(
        editor,
        ctx.read_only(),
        word::move_next_word_start,
        Movement::Extend
    )
);

editor_action!(
    ExtendToPrevWordStart,
    "keydo_helix_movement.extend_to_prev_word_start",
    "Extend to Previous Word Start",
    "Extend the selection back to the start of the previous word.",
    "Movement",
    |editor, ctx| move_counted(
        editor,
        ctx.read_only(),
        word::move_prev_word_start,
        Movement::Extend
    )
);

editor_action!(
    ExtendToNextWordEnd,
    "keydo_helix_movement.extend_to_next_word_end",
    "Extend to Next Word End",
    "Extend the selection to the end of the next word.",
    "Movement",
    |editor, ctx| move_counted(editor, ctx.read_only(), word::move_next_word_end, Movement::Extend)
);

editor_action!(
    ExtendToPrevWordEnd,
    "keydo_helix_movement.extend_to_prev_word_end",
    "Extend to Previous Word End",
    "Extend the selection back to the end of the previous word.",
    "Movement",
    |editor, ctx| move_counted(editor, ctx.read_only(), word::move_prev_word_end, Movement::Extend)
);

editor_action!(
    ExtendToNextLongWordStart,
    "keydo_helix_movement.extend_to_next_long_word_start",
    "Extend to Next Long Word Start",
    "Extend the selection to the start of the next whitespace-delimited word.",
    "Movement",
    |editor, ctx| move_counted(
        editor,
        ctx.read_only(),
        word::move_next_long_word_start,
        Movement::Extend
    )
);

editor_action!(
    ExtendToPrevLongWordStart,
    "keydo_helix_movement.extend_to_prev_long_word_start",
    "Extend to Previous Long Word Start",
    "Extend the selection back to the start of the previous whitespace-delimited word.",
    "Movement",
    |editor, ctx| move_counted(
        editor,
        ctx.read_only(),
        word::move_prev_long_word_start,
        Movement::Extend
    )
);

editor_action!(
    ExtendToNextLongWordEnd,
    "keydo_helix_movement.extend_to_next_long_word_end",
    "Extend to Next Long Word End",
    "Extend the selection to the end of the next whitespace-delimited word.",
    "Movement",
    |editor, ctx| move_counted(
        editor,
        ctx.read_only(),
        word::move_next_long_word_end,
        Movement::Extend
    )
);

editor_action!(
    ExtendToPrevLongWordEnd,
    "keydo_helix_movement.extend_to_prev_long_word_end",
    "Extend to Previous Long Word End",
    "Extend the selection back to the end of the previous whitespace-delimited word.",
    "Movement",
    |editor, ctx| move_counted(
        editor,
        ctx.read_only(),
        word::move_prev_long_word_end,
        Movement::Extend
    )
);

editor_action!(
    ExtendToNextParagraph,
    "keydo_helix_movement.extend_to_next_paragraph",
    "Extend to Next Paragraph",
    "Extend the selection to the start of the next paragraph.",
    "Movement",
    |editor, ctx| move_counted(
        editor,
        ctx.read_only(),
        paragraph::move_next_paragraph,
        Movement::Extend
    )
);

editor_action!(
    ExtendToPrevParagraph,
    "keydo_helix_movement.extend_to_prev_paragraph",
    "Extend to Previous Paragraph",
    "Extend the selection back to the start of the previous paragraph.",
    "Movement",
    |editor, ctx| move_counted(
        editor,
        ctx.read_only(),
        paragraph::move_prev_paragraph,
        Movement::Extend
    )
);

editor_action!(
    ExtendToLineStart,
    "keydo_helix_movement.extend_to_line_start",
    "Extend to Line Start",
    "Extend the selection to the first column of the line.",
    "Movement",
    |editor, _ctx| go_to(editor, motion::goto_line_start, Movement::Extend)
);

editor_action!(
    ExtendToLineEnd,
    "keydo_helix_movement.extend_to_line_end",
    "Extend to Line End",
    "Extend the selection to the last character of the line.",
    "Movement",
    |editor, _ctx| go_to(editor, motion::goto_line_end, Movement::Extend)
);

editor_action!(
    ExtendToFirstNonWhitespace,
    "keydo_helix_movement.extend_to_first_non_whitespace",
    "Extend to First Non-Whitespace",
    "Extend the selection to the first non-whitespace character of the line.",
    "Movement",
    |editor, _ctx| go_to(editor, motion::goto_first_nonwhitespace, Movement::Extend)
);

editor_action!(
    ExtendToFileStart,
    "keydo_helix_movement.extend_to_file_start",
    "Extend to File Start",
    "Extend the selection to the beginning of the file, or to line <count>.",
    "Movement",
    |editor, ctx| {
        let count = ctx.pending_keys().count;
        keydo_jump_list::jump(&mut ctx.in_window_mut(), editor, |editor| match count {
            Some(line) => editor.goto_line(line.get(), Movement::Extend),
            None => go_to(editor, motion::goto_file_start, Movement::Extend),
        })
    }
);

editor_action!(
    ExtendToLastLine,
    "keydo_helix_movement.extend_to_last_line",
    "Extend to Last Line",
    "Extend the selection to the last line of the file.",
    "Movement",
    |editor, ctx| {
        keydo_jump_list::jump(&mut ctx.in_window_mut(), editor, |editor| {
            go_to(editor, motion::goto_last_line, Movement::Extend)
        })
    }
);

editor_action!(
    ExtendToLastEdit,
    "keydo_helix_movement.extend_to_last_edit",
    "Extend to Last Edit",
    "Extend the selection to where this buffer was last edited.",
    "Movement",
    |editor, ctx| { super::goto_last_edit(editor, ctx, true) }
);

editor_action!(
    ExtendToLine,
    "keydo_helix_movement.extend_to_line",
    "Extend to Line",
    "Extend the selection to line <count>, or to the last line without a count.",
    "Movement",
    |editor, ctx| {
        let count = ctx.pending_keys().count;
        keydo_jump_list::jump(&mut ctx.in_window_mut(), editor, |editor| match count {
            Some(line) => editor.goto_line(line.get(), Movement::Extend),
            None => go_to(editor, motion::goto_last_line, Movement::Extend),
        })
    }
);

editor_action!(
    ExtendToColumn,
    "keydo_helix_movement.extend_to_column",
    "Extend to Column",
    "Extend the selection to column <count> on its line.",
    "Movement",
    |editor, ctx| move_counted(editor, ctx.read_only(), motion::goto_column, Movement::Extend)
);

editor_action!(
    ExtendHalfPageUp,
    "keydo_helix_movement.extend_half_page_up",
    "Extend Half Page Up",
    "Extend the selection up by half of the viewport height.",
    "Movement",
    |editor, ctx, area, mode| editor.move_half_page_up(
        Movement::Extend,
        area,
        mode,
        ctx.in_window()
    )
);

editor_action!(
    ExtendHalfPageDown,
    "keydo_helix_movement.extend_half_page_down",
    "Extend Half Page Down",
    "Extend the selection down by half of the viewport height.",
    "Movement",
    |editor, ctx, area, mode| editor.move_half_page_down(
        Movement::Extend,
        area,
        mode,
        ctx.in_window()
    )
);

editor_action!(
    ExtendPageUp,
    "keydo_helix_movement.extend_page_up",
    "Extend Page Up",
    "Extend the selection up by the viewport height.",
    "Movement",
    |editor, ctx, area, mode| editor.move_page_up(Movement::Extend, area, mode, ctx.in_window())
);

editor_action!(
    ExtendPageDown,
    "keydo_helix_movement.extend_page_down",
    "Extend Page Down",
    "Extend the selection down by the viewport height.",
    "Movement",
    |editor, ctx, area, mode| editor.move_page_down(Movement::Extend, area, mode, ctx.in_window())
);

editor_action!(
    ExtendToWindowTop,
    "keydo_helix_movement.extend_to_window_top",
    "Extend to Window Top",
    "Extend the selection to the top of the viewport.",
    "Movement",
    |editor, ctx, area, mode| editor.goto_window(
        ViewAlign::Top,
        Movement::Extend,
        area,
        mode,
        ctx.in_window()
    )
);

editor_action!(
    ExtendToWindowCenter,
    "keydo_helix_movement.extend_to_window_center",
    "Extend to Window Center",
    "Extend the selection to the middle of the viewport.",
    "Movement",
    |editor, ctx, area, mode| editor.goto_window(
        ViewAlign::Center,
        Movement::Extend,
        area,
        mode,
        ctx.in_window()
    )
);

editor_action!(
    ExtendToWindowBottom,
    "keydo_helix_movement.extend_to_window_bottom",
    "Extend to Window Bottom",
    "Extend the selection to the bottom of the viewport.",
    "Movement",
    |editor, ctx, area, mode| editor.goto_window(
        ViewAlign::Bottom,
        Movement::Extend,
        area,
        mode,
        ctx.in_window()
    )
);

editor_action!(
    ExtendToMatchingBracket,
    "keydo_helix_movement.extend_to_matching_bracket",
    "Extend to Matching Bracket",
    "Extend the selection to the bracket matching the one under the cursor.",
    "Movement",
    |editor, _ctx| editor.transform_selection(|buffer, range| {
        let text = buffer.rope().slice(..);
        motion::goto_matching_bracket(text, buffer.syntax(), range, Movement::Extend)
    })
);

editor_action!(
    ExtendScrollUp,
    "keydo_helix_movement.extend_scroll_up",
    "Extend Scroll Up",
    "Scroll the view up one line, extending the selection if the cursor is pulled along.",
    "View",
    |editor, ctx, area, mode| editor.scroll_view(
        1,
        Direction::Backward,
        Movement::Extend,
        area,
        mode,
        ctx.in_window()
    )
);

editor_action!(
    ExtendScrollDown,
    "keydo_helix_movement.extend_scroll_down",
    "Extend Scroll Down",
    "Scroll the view down one line, extending the selection if the cursor is pulled along.",
    "View",
    |editor, ctx, area, mode| editor.scroll_view(
        1,
        Direction::Forward,
        Movement::Extend,
        area,
        mode,
        ctx.in_window()
    )
);
