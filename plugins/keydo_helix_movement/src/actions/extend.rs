//! Extend-flavored actions for select mode: identical motions to the ones
//! in [`super::movement`] and [`super::view`], but the anchor stays put.

use keydo_core::movement::Direction;
use keydo_core::movement::Movement;
use keydo_core::tui::widget::document::ViewAlign;

use super::count;
use super::editor_action;

editor_action!(
    ExtendCharLeft,
    "keydo_helix_movement.extend_char_left",
    "Extend Character Left",
    "Extend the selection left by one character.",
    "Movement",
    |editor, ctx| editor.move_char_left(count(ctx.read_only()), Movement::Extend)
);

editor_action!(
    ExtendCharRight,
    "keydo_helix_movement.extend_char_right",
    "Extend Character Right",
    "Extend the selection right by one character.",
    "Movement",
    |editor, ctx| editor.move_char_right(count(ctx.read_only()), Movement::Extend)
);

editor_action!(
    ExtendLineUp,
    "keydo_helix_movement.extend_line_up",
    "Extend Line Up",
    "Extend the selection up by one logical line (`gj`/`gk` binding); soft-wrap-agnostic.",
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
    ExtendLineDown,
    "keydo_helix_movement.extend_line_down",
    "Extend Line Down",
    "Extend the selection down by one logical line (`gj`/`gk` binding); soft-wrap-agnostic.",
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
    ExtendVisualLineUp,
    "keydo_helix_movement.extend_visual_line_up",
    "Extend Visual Line Up",
    "Extend the selection up by one visual line (`j`/`k` binding); crosses soft-wrap boundaries and preserves the column across shorter lines.",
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
    ExtendVisualLineDown,
    "keydo_helix_movement.extend_visual_line_down",
    "Extend Visual Line Down",
    "Extend the selection down by one visual line (`j`/`k` binding); crosses soft-wrap boundaries and preserves the column across shorter lines.",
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
    ExtendNextWordStart,
    "keydo_helix_movement.extend_next_word_start",
    "Extend Next Word Start",
    "Extend the selection to the start of the next word.",
    "Movement",
    |editor, ctx| editor.move_next_word_start(count(ctx.read_only()), Movement::Extend)
);

editor_action!(
    ExtendPrevWordStart,
    "keydo_helix_movement.extend_prev_word_start",
    "Extend Previous Word Start",
    "Extend the selection back to the start of the previous word.",
    "Movement",
    |editor, ctx| editor.move_prev_word_start(count(ctx.read_only()), Movement::Extend)
);

editor_action!(
    ExtendNextWordEnd,
    "keydo_helix_movement.extend_next_word_end",
    "Extend Next Word End",
    "Extend the selection to the end of the next word.",
    "Movement",
    |editor, ctx| editor.move_next_word_end(count(ctx.read_only()), Movement::Extend)
);

editor_action!(
    ExtendPrevWordEnd,
    "keydo_helix_movement.extend_prev_word_end",
    "Extend Previous Word End",
    "Extend the selection back to the end of the previous word.",
    "Movement",
    |editor, ctx| editor.move_prev_word_end(count(ctx.read_only()), Movement::Extend)
);

editor_action!(
    ExtendNextLongWordStart,
    "keydo_helix_movement.extend_next_long_word_start",
    "Extend Next Long Word Start",
    "Extend the selection to the start of the next whitespace-delimited word.",
    "Movement",
    |editor, ctx| editor.move_next_long_word_start(count(ctx.read_only()), Movement::Extend)
);

editor_action!(
    ExtendPrevLongWordStart,
    "keydo_helix_movement.extend_prev_long_word_start",
    "Extend Previous Long Word Start",
    "Extend the selection back to the start of the previous whitespace-delimited word.",
    "Movement",
    |editor, ctx| editor.move_prev_long_word_start(count(ctx.read_only()), Movement::Extend)
);

editor_action!(
    ExtendNextLongWordEnd,
    "keydo_helix_movement.extend_next_long_word_end",
    "Extend Next Long Word End",
    "Extend the selection to the end of the next whitespace-delimited word.",
    "Movement",
    |editor, ctx| editor.move_next_long_word_end(count(ctx.read_only()), Movement::Extend)
);

editor_action!(
    ExtendPrevLongWordEnd,
    "keydo_helix_movement.extend_prev_long_word_end",
    "Extend Previous Long Word End",
    "Extend the selection back to the end of the previous whitespace-delimited word.",
    "Movement",
    |editor, ctx| editor.move_prev_long_word_end(count(ctx.read_only()), Movement::Extend)
);

editor_action!(
    ExtendNextParagraph,
    "keydo_helix_movement.extend_next_paragraph",
    "Extend Next Paragraph",
    "Extend the selection to the start of the next paragraph.",
    "Movement",
    |editor, ctx| editor.move_next_paragraph(count(ctx.read_only()), Movement::Extend)
);

editor_action!(
    ExtendPrevParagraph,
    "keydo_helix_movement.extend_prev_paragraph",
    "Extend Previous Paragraph",
    "Extend the selection back to the start of the previous paragraph.",
    "Movement",
    |editor, ctx| editor.move_prev_paragraph(count(ctx.read_only()), Movement::Extend)
);

editor_action!(
    ExtendLineStart,
    "keydo_helix_movement.extend_line_start",
    "Extend to Line Start",
    "Extend the selection to the first column of the line.",
    "Movement",
    |editor, _ctx| editor.goto_line_start(Movement::Extend)
);

editor_action!(
    ExtendLineEnd,
    "keydo_helix_movement.extend_line_end",
    "Extend to Line End",
    "Extend the selection to the last character of the line.",
    "Movement",
    |editor, _ctx| editor.goto_line_end(Movement::Extend)
);

editor_action!(
    ExtendFirstNonWhitespace,
    "keydo_helix_movement.extend_first_nonwhitespace",
    "Extend to First Non-Whitespace",
    "Extend the selection to the first non-whitespace character of the line.",
    "Movement",
    |editor, _ctx| editor.goto_first_nonwhitespace(Movement::Extend)
);

editor_action!(
    ExtendFileStart,
    "keydo_helix_movement.extend_file_start",
    "Extend to File Start",
    "Extend the selection to the beginning of the file, or to line <count>.",
    "Movement",
    |editor, ctx| {
        let count = ctx.pending_keys().count;
        keydo_jump_list::jump(&mut ctx.in_window_mut(), editor, |editor| match count {
            Some(line) => editor.goto_line(line.get(), Movement::Extend),
            None => editor.goto_file_start(Movement::Extend),
        })
    }
);

editor_action!(
    ExtendLastLine,
    "keydo_helix_movement.extend_last_line",
    "Extend to Last Line",
    "Extend the selection to the last line of the file.",
    "Movement",
    |editor, ctx| {
        keydo_jump_list::jump(&mut ctx.in_window_mut(), editor, |editor| {
            editor.goto_last_line(Movement::Extend)
        })
    }
);

editor_action!(
    ExtendLastEdit,
    "keydo_helix_movement.extend_last_edit",
    "Extend to Last Edit",
    "Extend the selection to where this buffer was last edited.",
    "Movement",
    |editor, ctx| { super::goto_last_edit(editor, ctx, true) }
);

editor_action!(
    ExtendLine,
    "keydo_helix_movement.extend_line",
    "Extend to Line",
    "Extend the selection to line <count>, or to the last line without a count.",
    "Movement",
    |editor, ctx| {
        let count = ctx.pending_keys().count;
        keydo_jump_list::jump(&mut ctx.in_window_mut(), editor, |editor| match count {
            Some(line) => editor.goto_line(line.get(), Movement::Extend),
            None => editor.goto_last_line(Movement::Extend),
        })
    }
);

editor_action!(
    ExtendColumn,
    "keydo_helix_movement.extend_column",
    "Extend to Column",
    "Extend the selection to column <count> on its line.",
    "Movement",
    |editor, ctx| editor.goto_column(count(ctx.read_only()) as usize, Movement::Extend)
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
    ExtendWindowTop,
    "keydo_helix_movement.extend_window_top",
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
    ExtendWindowCenter,
    "keydo_helix_movement.extend_window_center",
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
    ExtendWindowBottom,
    "keydo_helix_movement.extend_window_bottom",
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
    ExtendMatchingBracket,
    "keydo_helix_movement.extend_matching_bracket",
    "Extend to Matching Bracket",
    "Extend the selection to the bracket matching the one under the cursor.",
    "Movement",
    |editor, _ctx| editor.goto_matching_bracket(Movement::Extend)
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
