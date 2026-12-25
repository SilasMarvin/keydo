//! Operators, the shorthands for one with its motion, and what they take besides motions.

use keydo_core::action::KeyChoices;
use keydo_core::action::WidgetActionOutcome;
use keydo_core::comment::CommentStyle;
use keydo_core::tui::widget::editor::Editor;

use super::editor_action;
use crate::engine::EditorCtx;
use crate::engine::escape;
use crate::engine::hold;
use crate::engine::name_register;
use crate::engine::object;
use crate::engine::operate;
use crate::engine::operator;
use crate::engine::resume;
use crate::engine::take_pending;
use crate::motion::Motion;
use crate::object::Object;
use crate::operator::Case;
use crate::operator::Operator;
use crate::operator::Target;

fn operate_now(editor: &mut Editor, ctx: &mut EditorCtx<'_>, operator: Operator, target: Target) {
    let pending = take_pending(ctx);
    operate(editor, ctx, operator, target, pending);
}

fn read_object(ctx: &mut EditorCtx<'_>, around: bool) -> WidgetActionOutcome<Editor> {
    let held = hold(ctx);
    let (parens, square) = (Object::Bracketed('(', ')'), Object::Bracketed('[', ']'));
    let (curly, angle) = (Object::Bracketed('{', '}'), Object::Bracketed('<', '>'));
    let objects = KeyChoices::new()
        .key('w', "Word", Object::Word { long: false })
        .key('W', "Long Word", Object::Word { long: true })
        .key('p', "Paragraph", Object::Paragraph)
        .key('(', "Parentheses", parens)
        .key(')', "Parentheses", parens)
        .key('b', "Parentheses", parens)
        .key('[', "Square Brackets", square)
        .key(']', "Square Brackets", square)
        .key('{', "Curly Braces", curly)
        .key('}', "Curly Braces", curly)
        .key('B', "Curly Braces", curly)
        .key('<', "Angle Brackets", angle)
        .key('>', "Angle Brackets", angle)
        .key('"', "Double Quotes", Object::Quoted('"'))
        .key('\'', "Single Quotes", Object::Quoted('\''))
        .key('`', "Backticks", Object::Quoted('`'));
    WidgetActionOutcome::choose_key(objects, move |editor: &mut Editor, named, ctx| {
        resume(ctx, held);
        object(editor, ctx, named, around);
        Ok(WidgetActionOutcome::done())
    })
}

fn read_register(ctx: &mut EditorCtx<'_>) -> WidgetActionOutcome<Editor> {
    let held = hold(ctx);
    WidgetActionOutcome::read_char(move |_: &mut Editor, name, ctx| {
        resume(ctx, held);
        name_register(ctx, name);
        Ok(WidgetActionOutcome::done())
    })
}

editor_action!(
    Delete,
    "delete",
    "Delete",
    "Delete what the next motion covers, lines when doubled, or the selection.",
    "Editing",
    |editor, ctx| operator(editor, ctx, Operator::Delete)
);

editor_action!(
    Change,
    "change",
    "Change",
    "Delete what the next motion covers, lines when doubled, or the selection, and insert.",
    "Editing",
    |editor, ctx| operator(editor, ctx, Operator::Change)
);

editor_action!(
    Yank,
    "yank",
    "Yank",
    "Yank what the next motion covers, lines when doubled, or the selection.",
    "Editing",
    |editor, ctx| operator(editor, ctx, Operator::Yank)
);

editor_action!(
    Indent,
    "indent",
    "Indent",
    "Indent the lines the next motion covers, or the selected ones.",
    "Editing",
    |editor, ctx| operator(editor, ctx, Operator::Indent)
);

editor_action!(
    Unindent,
    "unindent",
    "Unindent",
    "Unindent the lines the next motion covers, or the selected ones.",
    "Editing",
    |editor, ctx| operator(editor, ctx, Operator::Unindent)
);

editor_action!(
    Reindent,
    "reindent",
    "Reindent",
    "Indent the lines the next motion covers as their language's indent query says.",
    "Editing",
    |editor, ctx| operator(editor, ctx, Operator::Reindent)
);

editor_action!(
    SwitchToLowercase,
    "switch_to_lowercase",
    "Switch to Lowercase",
    "Make what the next motion covers, or the selection, lowercase.",
    "Editing",
    |editor, ctx| operator(editor, ctx, Operator::Case(Case::Lower))
);

editor_action!(
    SwitchToUppercase,
    "switch_to_uppercase",
    "Switch to Uppercase",
    "Make what the next motion covers, or the selection, uppercase.",
    "Editing",
    |editor, ctx| operator(editor, ctx, Operator::Case(Case::Upper))
);

editor_action!(
    SwitchCase,
    "switch_case",
    "Switch Case",
    "Switch the case of what the next motion covers, or of the selection.",
    "Editing",
    |editor, ctx| operator(editor, ctx, Operator::Case(Case::Toggle))
);

editor_action!(
    ToggleComments,
    "toggle_comments",
    "Toggle Comments",
    "Comment or uncomment the lines the next motion covers, or the selected ones.",
    "Editing",
    |editor, ctx| operator(editor, ctx, Operator::Comment(CommentStyle::Either))
);

editor_action!(
    DeleteChar,
    "delete_char",
    "Delete Character",
    "Delete the character under the cursor.",
    "Editing",
    |editor, ctx| operate_now(editor, ctx, Operator::Delete, Target::Motion(Motion::Right))
);

editor_action!(
    DeleteCharBack,
    "delete_char_back",
    "Delete Character Back",
    "Delete the character before the cursor.",
    "Editing",
    |editor, ctx| operate_now(editor, ctx, Operator::Delete, Target::Motion(Motion::Left))
);

editor_action!(
    DeleteToLineEnd,
    "delete_to_line_end",
    "Delete to Line End",
    "Delete to the end of the line.",
    "Editing",
    |editor, ctx| operate_now(editor, ctx, Operator::Delete, Target::Motion(Motion::LineEnd))
);

editor_action!(
    ChangeToLineEnd,
    "change_to_line_end",
    "Change to Line End",
    "Delete to the end of the line and insert.",
    "Editing",
    |editor, ctx| operate_now(editor, ctx, Operator::Change, Target::Motion(Motion::LineEnd))
);

editor_action!(
    SubstituteChar,
    "substitute_char",
    "Substitute Character",
    "Delete the character under the cursor and insert.",
    "Editing",
    |editor, ctx| operate_now(editor, ctx, Operator::Change, Target::Motion(Motion::Right))
);

editor_action!(
    SubstituteLine,
    "substitute_line",
    "Substitute Line",
    "Empty the line and insert.",
    "Editing",
    |editor, ctx| operate_now(editor, ctx, Operator::Change, Target::Lines)
);

editor_action!(
    YankToLineEnd,
    "yank_to_line_end",
    "Yank to Line End",
    "Yank to the end of the line.",
    "Editing",
    |editor, ctx| operate_now(editor, ctx, Operator::Yank, Target::Motion(Motion::LineEnd))
);

editor_action!(
    SelectInsideTextObject,
    "select_inside_text_object",
    "Select Inside Text Object",
    "Take the inside of the object the next key names.",
    "Selection",
    outcome | _editor,
    ctx | read_object(ctx, false)
);

editor_action!(
    SelectAroundTextObject,
    "select_around_text_object",
    "Select Around Text Object",
    "Take the object the next key names, with what surrounds it.",
    "Selection",
    outcome | _editor,
    ctx | read_object(ctx, true)
);

editor_action!(
    NameRegister,
    "name_register",
    "Name Register",
    "Use the register the next key names for the next yank, delete or paste.",
    "Clipboard",
    outcome | _editor,
    ctx | read_register(ctx)
);

editor_action!(
    CancelCommand,
    "cancel_command",
    "Cancel Command",
    "Drop the command being typed, or every cursor but the primary when there is none.",
    "Modes",
    |editor, ctx| escape(editor, ctx)
);
