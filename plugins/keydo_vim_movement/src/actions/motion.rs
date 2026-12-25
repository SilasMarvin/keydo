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

editor_action!(Left, "left", "Left", "Go left a character.", "Movement", |editor, ctx| motion(
    editor,
    ctx,
    Motion::Left
));

editor_action!(Right, "right", "Right", "Go right a character.", "Movement", |editor, ctx| motion(
    editor,
    ctx,
    Motion::Right
));

editor_action!(
    LineDown,
    "line_down",
    "Line Down",
    "Go down a line, keeping the column.",
    "Movement",
    |editor, ctx| motion(editor, ctx, Motion::Lines(Direction::Forward))
);

editor_action!(
    LineUp,
    "line_up",
    "Line Up",
    "Go up a line, keeping the column.",
    "Movement",
    |editor, ctx| motion(editor, ctx, Motion::Lines(Direction::Backward))
);

editor_action!(
    RowDown,
    "row_down",
    "Row Down",
    "Go down a row as soft wrap draws them.",
    "Movement",
    |editor, ctx| motion(editor, ctx, Motion::Rows(Direction::Forward))
);

editor_action!(
    RowUp,
    "row_up",
    "Row Up",
    "Go up a row as soft wrap draws them.",
    "Movement",
    |editor, ctx| motion(editor, ctx, Motion::Rows(Direction::Backward))
);

editor_action!(
    NextWordStart,
    "next_word_start",
    "Next Word Start",
    "Go to the start of the next word.",
    "Movement",
    |editor, ctx| motion(
        editor,
        ctx,
        Motion::WordStart { direction: Direction::Forward, long: false }
    )
);

editor_action!(
    PrevWordStart,
    "prev_word_start",
    "Previous Word Start",
    "Go back to the start of a word.",
    "Movement",
    |editor, ctx| motion(
        editor,
        ctx,
        Motion::WordStart { direction: Direction::Backward, long: false }
    )
);

editor_action!(
    NextWordEnd,
    "next_word_end",
    "Next Word End",
    "Go to the end of a word.",
    "Movement",
    |editor, ctx| motion(
        editor,
        ctx,
        Motion::WordEnd { direction: Direction::Forward, long: false }
    )
);

editor_action!(
    PrevWordEnd,
    "prev_word_end",
    "Previous Word End",
    "Go back to the end of the previous word.",
    "Movement",
    |editor, ctx| motion(
        editor,
        ctx,
        Motion::WordEnd { direction: Direction::Backward, long: false }
    )
);

editor_action!(
    NextLongWordStart,
    "next_long_word_start",
    "Next Long Word Start",
    "Go to the start of the next whitespace-delimited word.",
    "Movement",
    |editor, ctx| motion(
        editor,
        ctx,
        Motion::WordStart { direction: Direction::Forward, long: true }
    )
);

editor_action!(
    PrevLongWordStart,
    "prev_long_word_start",
    "Previous Long Word Start",
    "Go back to the start of a whitespace-delimited word.",
    "Movement",
    |editor, ctx| motion(
        editor,
        ctx,
        Motion::WordStart { direction: Direction::Backward, long: true }
    )
);

editor_action!(
    NextLongWordEnd,
    "next_long_word_end",
    "Next Long Word End",
    "Go to the end of a whitespace-delimited word.",
    "Movement",
    |editor, ctx| motion(
        editor,
        ctx,
        Motion::WordEnd { direction: Direction::Forward, long: true }
    )
);

editor_action!(
    PrevLongWordEnd,
    "prev_long_word_end",
    "Previous Long Word End",
    "Go back to the end of the previous whitespace-delimited word.",
    "Movement",
    |editor, ctx| motion(
        editor,
        ctx,
        Motion::WordEnd { direction: Direction::Backward, long: true }
    )
);

editor_action!(
    LineStart,
    "line_start",
    "Line Start",
    "Go to the first column of the line.",
    "Movement",
    |editor, ctx| motion(editor, ctx, Motion::LineStart)
);

editor_action!(
    FirstNonBlank,
    "first_non_blank",
    "First Non-Blank",
    "Go to the first character of the line that is not whitespace.",
    "Movement",
    |editor, ctx| motion(editor, ctx, Motion::FirstNonBlank)
);

editor_action!(
    LineEnd,
    "line_end",
    "Line End",
    "Go to the end of the line, or with a count, of a line below.",
    "Movement",
    |editor, ctx| motion(editor, ctx, Motion::LineEnd)
);

editor_action!(
    LastNonBlank,
    "last_non_blank",
    "Last Non-Blank",
    "Go to the last character of the line that is not whitespace.",
    "Movement",
    |editor, ctx| motion(editor, ctx, Motion::LastNonBlank)
);

editor_action!(
    Column,
    "column",
    "Column",
    "Go to the column of the line a count gives.",
    "Movement",
    |editor, ctx| motion(editor, ctx, Motion::Column)
);

editor_action!(
    NextLineFirstNonBlank,
    "next_line_first_non_blank",
    "Next Line First Non-Blank",
    "Go to the first word of the next line.",
    "Movement",
    |editor, ctx| motion(editor, ctx, Motion::LinesFirstNonBlank(Direction::Forward))
);

editor_action!(
    PrevLineFirstNonBlank,
    "prev_line_first_non_blank",
    "Previous Line First Non-Blank",
    "Go to the first word of the previous line.",
    "Movement",
    |editor, ctx| motion(editor, ctx, Motion::LinesFirstNonBlank(Direction::Backward))
);

editor_action!(
    CurrentLine,
    "current_line",
    "Current Line",
    "Go to the first word of the line, or with a count, of a line below.",
    "Movement",
    |editor, ctx| motion(editor, ctx, Motion::CurrentLine)
);

editor_action!(
    FirstLine,
    "first_line",
    "First Line",
    "Go to the first line, or to the line a count gives.",
    "Movement",
    |editor, ctx| motion(editor, ctx, Motion::FirstLine)
);

editor_action!(
    LastLine,
    "last_line",
    "Last Line",
    "Go to the last line, or to the line a count gives.",
    "Movement",
    |editor, ctx| motion(editor, ctx, Motion::LastLine)
);

editor_action!(
    MatchingBracket,
    "matching_bracket",
    "Matching Bracket",
    "Go to the bracket matching the next one on the line, or that percentage of the way through the file with a count.",
    "Movement",
    |editor, ctx| motion(editor, ctx, Motion::Bracket)
);

editor_action!(
    NextParagraph,
    "next_paragraph",
    "Next Paragraph",
    "Go to the blank line after the paragraph.",
    "Movement",
    |editor, ctx| motion(editor, ctx, Motion::Paragraph(Direction::Forward))
);

editor_action!(
    PrevParagraph,
    "prev_paragraph",
    "Previous Paragraph",
    "Go to the blank line before the paragraph.",
    "Movement",
    |editor, ctx| motion(editor, ctx, Motion::Paragraph(Direction::Backward))
);

editor_action!(
    FindChar,
    "find_char",
    "Find Character",
    "Go to the next key typed, later on the line.",
    "Movement",
    outcome | _editor,
    ctx | read_find(ctx, Direction::Forward, false)
);

editor_action!(
    FindCharBack,
    "find_char_back",
    "Find Character Back",
    "Go to the next key typed, earlier on the line.",
    "Movement",
    outcome | _editor,
    ctx | read_find(ctx, Direction::Backward, false)
);

editor_action!(
    TillChar,
    "till_char",
    "Till Character",
    "Go to just before the next key typed, later on the line.",
    "Movement",
    outcome | _editor,
    ctx | read_find(ctx, Direction::Forward, true)
);

editor_action!(
    TillCharBack,
    "till_char_back",
    "Till Character Back",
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
