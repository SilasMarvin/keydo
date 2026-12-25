//! Moving between the functions, types and other objects of the syntax tree (`]f`, `[f` and so on).

use keydo_core::context::CtxMut;
use keydo_core::context::Of;
use keydo_core::movement::Direction;
use keydo_core::movement::Movement;
use keydo_core::notification::Notification;
use keydo_core::notification::UserNotification;
use keydo_core::syntax::textobject::SyntaxObject;
use keydo_core::tui::widget::editor::Editor;

use super::count;
use super::editor_action;
use crate::last_motion::make_motion;
use crate::textobject::goto_object;

/// Tells the user that no language at a cursor marks `object`, or the `part` of it asked for.
pub(super) fn report_unmarked(
    editor: &Editor,
    part: &str,
    object: SyntaxObject,
    ctx: &mut CtxMut<'_, Of<Editor>>,
) {
    let objects = match object {
        SyntaxObject::Function => "functions",
        SyntaxObject::Type => "types",
        SyntaxObject::Parameter => "parameters",
        SyntaxObject::Comment => "comments",
        SyntaxObject::Test => "tests",
        SyntaxObject::Entry => "entries",
        SyntaxObject::Element => "elements",
        _ => "these objects",
    };
    let message = if editor.document().buffer().read().syntax().is_some() {
        format!("This language's queries don't mark {part}{objects}")
    } else {
        "This file has no syntax tree. `kdc --health` shows which grammars are built".to_owned()
    };
    ctx.dispatch().dispatch_event::<UserNotification>(Notification::info(message));
}

fn goto(
    editor: &mut Editor,
    object: SyntaxObject,
    direction: Direction,
    behaviour: Movement,
    ctx: &mut CtxMut<'_, Of<Editor>>,
) {
    let count = count(ctx.read_only()).into();
    make_motion(editor, ctx, behaviour, move |editor, behaviour, ctx| {
        goto_counted(editor, object, direction, count, behaviour, ctx)
    });
}

fn goto_counted(
    editor: &mut Editor,
    object: SyntaxObject,
    direction: Direction,
    count: usize,
    behaviour: Movement,
    ctx: &mut CtxMut<'_, Of<Editor>>,
) {
    let found = {
        let buffer = editor.document().buffer().read();
        let selection = editor.document().selection().clone();
        let text = buffer.rope().slice(..);
        let languages = ctx.runtime().languages();
        buffer.syntax().and_then(|syntax| {
            goto_object(text, syntax, languages, selection, object, direction, count, behaviour)
        })
    };
    match found {
        Some(found) => keydo_jump_list::jump(&mut ctx.in_window_mut(), editor, |editor| {
            editor.set_selection(found);
        }),
        None => report_unmarked(editor, "", object, ctx),
    }
}

/// The four actions that go or extend to the next or previous `$object`.
macro_rules! goto_actions {
    ($object:ident, $id:literal, $title:literal, $what:literal,
     $goto_next:ident, $goto_prev:ident, $extend_next:ident, $extend_prev:ident) => {
        editor_action!(
            $goto_next,
            concat!("keydo_helix_movement.goto_next_", $id),
            concat!("Go to Next ", $title),
            concat!("Select the next ", $what, "."),
            "Movement",
            |editor, ctx| goto(
                editor,
                SyntaxObject::$object,
                Direction::Forward,
                Movement::Move,
                ctx
            )
        );
        editor_action!(
            $goto_prev,
            concat!("keydo_helix_movement.goto_prev_", $id),
            concat!("Go to Previous ", $title),
            concat!("Select the previous ", $what, "."),
            "Movement",
            |editor, ctx| goto(
                editor,
                SyntaxObject::$object,
                Direction::Backward,
                Movement::Move,
                ctx
            )
        );
        editor_action!(
            $extend_next,
            concat!("keydo_helix_movement.extend_to_next_", $id),
            concat!("Extend to Next ", $title),
            concat!("Extend the selection to the next ", $what, "."),
            "Movement",
            |editor, ctx| goto(
                editor,
                SyntaxObject::$object,
                Direction::Forward,
                Movement::Extend,
                ctx
            )
        );
        editor_action!(
            $extend_prev,
            concat!("keydo_helix_movement.extend_to_prev_", $id),
            concat!("Extend to Previous ", $title),
            concat!("Extend the selection to the previous ", $what, "."),
            "Movement",
            |editor, ctx| goto(
                editor,
                SyntaxObject::$object,
                Direction::Backward,
                Movement::Extend,
                ctx
            )
        );
    };
}

goto_actions!(
    Function,
    "function",
    "Function",
    "function",
    GotoNextFunction,
    GotoPrevFunction,
    ExtendToNextFunction,
    ExtendToPrevFunction
);

goto_actions!(
    Type,
    "type",
    "Type",
    "type definition",
    GotoNextType,
    GotoPrevType,
    ExtendToNextType,
    ExtendToPrevType
);

goto_actions!(
    Parameter,
    "parameter",
    "Parameter",
    "parameter or argument",
    GotoNextParameter,
    GotoPrevParameter,
    ExtendToNextParameter,
    ExtendToPrevParameter
);

goto_actions!(
    Comment,
    "comment",
    "Comment",
    "comment",
    GotoNextComment,
    GotoPrevComment,
    ExtendToNextComment,
    ExtendToPrevComment
);

goto_actions!(
    Test,
    "test",
    "Test",
    "test",
    GotoNextTest,
    GotoPrevTest,
    ExtendToNextTest,
    ExtendToPrevTest
);

goto_actions!(
    Entry,
    "entry",
    "Entry",
    "entry of a collection",
    GotoNextEntry,
    GotoPrevEntry,
    ExtendToNextEntry,
    ExtendToPrevEntry
);

goto_actions!(
    Element,
    "element",
    "Element",
    "XML, HTML or JSX element",
    GotoNextElement,
    GotoPrevElement,
    ExtendToNextElement,
    ExtendToPrevElement
);
