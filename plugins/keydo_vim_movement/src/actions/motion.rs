//! Motions.

use keydo_core::action::WidgetActionOutcome;
use keydo_core::movement::Direction;
use keydo_core::tui::widget::editor::Editor;

use super::editor_action;
use crate::engine::EditorCtx;
use crate::engine::find;
use crate::engine::hold;
use crate::engine::motion;
use crate::engine::repeat_find;
use crate::engine::resume;
use crate::motion::Find;
use crate::motion::Motion;

fn read_find(
    ctx: &mut EditorCtx<'_>,
    direction: Direction,
    till: bool,
) -> WidgetActionOutcome<Editor> {
    let held = hold(ctx);
    WidgetActionOutcome::read_char(move |editor: &mut Editor, ch, ctx| {
        resume(ctx, held);
        find(editor, ctx, Find { ch, direction, till });
        Ok(WidgetActionOutcome::done())
    })
}

editor_action!(
    MoveCharLeft,
    "move_char_left",
    "Move Character Left",
    "Go left a character.",
    "Movement",
    |editor, ctx| motion(editor, ctx, Motion::Left)
);

editor_action!(
    MoveCharRight,
    "move_char_right",
    "Move Character Right",
    "Go right a character.",
    "Movement",
    |editor, ctx| motion(editor, ctx, Motion::Right)
);

editor_action!(
    MoveDownLine,
    "move_down_line",
    "Move Down Line",
    "Go down a line, keeping the column.",
    "Movement",
    |editor, ctx| motion(editor, ctx, Motion::Lines(Direction::Forward))
);

editor_action!(
    MoveUpLine,
    "move_up_line",
    "Move Up Line",
    "Go up a line, keeping the column.",
    "Movement",
    |editor, ctx| motion(editor, ctx, Motion::Lines(Direction::Backward))
);

editor_action!(
    MoveDownRow,
    "move_down_row",
    "Move Down Row",
    "Go down a row as soft wrap draws them.",
    "Movement",
    |editor, ctx| motion(editor, ctx, Motion::Rows(Direction::Forward))
);

editor_action!(
    MoveUpRow,
    "move_up_row",
    "Move Up Row",
    "Go up a row as soft wrap draws them.",
    "Movement",
    |editor, ctx| motion(editor, ctx, Motion::Rows(Direction::Backward))
);

editor_action!(
    MoveToNextWordStart,
    "move_to_next_word_start",
    "Move to Next Word Start",
    "Go to the start of the next word.",
    "Movement",
    |editor, ctx| motion(
        editor,
        ctx,
        Motion::WordStart { direction: Direction::Forward, long: false }
    )
);

editor_action!(
    MoveToPrevWordStart,
    "move_to_prev_word_start",
    "Move to Previous Word Start",
    "Go back to the start of a word.",
    "Movement",
    |editor, ctx| motion(
        editor,
        ctx,
        Motion::WordStart { direction: Direction::Backward, long: false }
    )
);

editor_action!(
    MoveToNextWordEnd,
    "move_to_next_word_end",
    "Move to Next Word End",
    "Go to the end of a word.",
    "Movement",
    |editor, ctx| motion(
        editor,
        ctx,
        Motion::WordEnd { direction: Direction::Forward, long: false }
    )
);

editor_action!(
    MoveToPrevWordEnd,
    "move_to_prev_word_end",
    "Move to Previous Word End",
    "Go back to the end of the previous word.",
    "Movement",
    |editor, ctx| motion(
        editor,
        ctx,
        Motion::WordEnd { direction: Direction::Backward, long: false }
    )
);

editor_action!(
    MoveToNextLongWordStart,
    "move_to_next_long_word_start",
    "Move to Next Long Word Start",
    "Go to the start of the next whitespace-delimited word.",
    "Movement",
    |editor, ctx| motion(
        editor,
        ctx,
        Motion::WordStart { direction: Direction::Forward, long: true }
    )
);

editor_action!(
    MoveToPrevLongWordStart,
    "move_to_prev_long_word_start",
    "Move to Previous Long Word Start",
    "Go back to the start of a whitespace-delimited word.",
    "Movement",
    |editor, ctx| motion(
        editor,
        ctx,
        Motion::WordStart { direction: Direction::Backward, long: true }
    )
);

editor_action!(
    MoveToNextLongWordEnd,
    "move_to_next_long_word_end",
    "Move to Next Long Word End",
    "Go to the end of a whitespace-delimited word.",
    "Movement",
    |editor, ctx| motion(
        editor,
        ctx,
        Motion::WordEnd { direction: Direction::Forward, long: true }
    )
);

editor_action!(
    MoveToPrevLongWordEnd,
    "move_to_prev_long_word_end",
    "Move to Previous Long Word End",
    "Go back to the end of the previous whitespace-delimited word.",
    "Movement",
    |editor, ctx| motion(
        editor,
        ctx,
        Motion::WordEnd { direction: Direction::Backward, long: true }
    )
);

editor_action!(
    GotoLineStart,
    "goto_line_start",
    "Go to Line Start",
    "Go to the first column of the line.",
    "Movement",
    |editor, ctx| motion(editor, ctx, Motion::LineStart)
);

editor_action!(
    GotoFirstNonBlank,
    "goto_first_non_blank",
    "Go to First Non-Blank",
    "Go to the first character of the line that is not whitespace.",
    "Movement",
    |editor, ctx| motion(editor, ctx, Motion::FirstNonBlank)
);

editor_action!(
    GotoLineEnd,
    "goto_line_end",
    "Go to Line End",
    "Go to the end of the line, or with a count, of a line below.",
    "Movement",
    |editor, ctx| motion(editor, ctx, Motion::LineEnd)
);

editor_action!(
    GotoLastNonBlank,
    "goto_last_non_blank",
    "Go to Last Non-Blank",
    "Go to the last character of the line that is not whitespace.",
    "Movement",
    |editor, ctx| motion(editor, ctx, Motion::LastNonBlank)
);

editor_action!(
    GotoColumn,
    "goto_column",
    "Go to Column",
    "Go to the column of the line a count gives.",
    "Movement",
    |editor, ctx| motion(editor, ctx, Motion::Column)
);

editor_action!(
    GotoNextLineFirstNonBlank,
    "goto_next_line_first_non_blank",
    "Go to Next Line First Non-Blank",
    "Go to the first word of the next line.",
    "Movement",
    |editor, ctx| motion(editor, ctx, Motion::LinesFirstNonBlank(Direction::Forward))
);

editor_action!(
    GotoPrevLineFirstNonBlank,
    "goto_prev_line_first_non_blank",
    "Go to Previous Line First Non-Blank",
    "Go to the first word of the previous line.",
    "Movement",
    |editor, ctx| motion(editor, ctx, Motion::LinesFirstNonBlank(Direction::Backward))
);

editor_action!(
    GotoCurrentLineFirstNonBlank,
    "goto_current_line_first_non_blank",
    "Go to Current Line First Non-Blank",
    "Go to the first word of the line, or with a count, of a line below.",
    "Movement",
    |editor, ctx| motion(editor, ctx, Motion::CurrentLine)
);

editor_action!(
    GotoFirstLine,
    "goto_first_line",
    "Go to First Line",
    "Go to the first line, or to the line a count gives.",
    "Movement",
    |editor, ctx| motion(editor, ctx, Motion::FirstLine)
);

editor_action!(
    GotoLastLine,
    "goto_last_line",
    "Go to Last Line",
    "Go to the last line, or to the line a count gives.",
    "Movement",
    |editor, ctx| motion(editor, ctx, Motion::LastLine)
);

editor_action!(
    GotoMatchingBracket,
    "goto_matching_bracket",
    "Go to Matching Bracket",
    "Go to the bracket matching the next one on the line, or that percentage of the way through the file with a count.",
    "Movement",
    |editor, ctx| motion(editor, ctx, Motion::Bracket)
);

editor_action!(
    MoveToNextParagraph,
    "move_to_next_paragraph",
    "Move to Next Paragraph",
    "Go to the blank line after the paragraph.",
    "Movement",
    |editor, ctx| motion(editor, ctx, Motion::Paragraph(Direction::Forward))
);

editor_action!(
    MoveToPrevParagraph,
    "move_to_prev_paragraph",
    "Move to Previous Paragraph",
    "Go to the blank line before the paragraph.",
    "Movement",
    |editor, ctx| motion(editor, ctx, Motion::Paragraph(Direction::Backward))
);

editor_action!(
    FindNextChar,
    "find_next_char",
    "Find Next Character",
    "Go to the next key typed, later on the line.",
    "Movement",
    outcome | _editor,
    ctx | read_find(ctx, Direction::Forward, false)
);

editor_action!(
    FindPrevChar,
    "find_prev_char",
    "Find Previous Character",
    "Go to the next key typed, earlier on the line.",
    "Movement",
    outcome | _editor,
    ctx | read_find(ctx, Direction::Backward, false)
);

editor_action!(
    FindTillNextChar,
    "find_till_next_char",
    "Find Till Next Character",
    "Go to just before the next key typed, later on the line.",
    "Movement",
    outcome | _editor,
    ctx | read_find(ctx, Direction::Forward, true)
);

editor_action!(
    FindTillPrevChar,
    "find_till_prev_char",
    "Find Till Previous Character",
    "Go to just after the next key typed, earlier on the line.",
    "Movement",
    outcome | _editor,
    ctx | read_find(ctx, Direction::Backward, true)
);

editor_action!(
    RepeatFind,
    "repeat_find",
    "Repeat Find",
    "Find the last character looked for on the line again.",
    "Movement",
    |editor, ctx| repeat_find(editor, ctx, false)
);

editor_action!(
    RepeatFindReversed,
    "repeat_find_reversed",
    "Repeat Find Reversed",
    "Find the last character looked for on the line again, the other way.",
    "Movement",
    |editor, ctx| repeat_find(editor, ctx, true)
);
