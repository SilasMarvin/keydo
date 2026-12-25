//! Mode-change actions: entering and leaving insert and select mode.

use keydo_clipboard::yank_into_register;
use keydo_core::context::CtxMut;
use keydo_core::context::Of;
use keydo_core::graphemes::prev_grapheme_boundary;
use keydo_core::indent::LineEdge;
use keydo_core::mode::Mode;
use keydo_core::mode::ModeId;
use keydo_core::selection::Range;
use keydo_core::tui::widget::editor::Editor;

use super::count;
use super::editor_action;
use crate::EditorInsert;
use crate::EditorNormal;
use crate::EditorSelect;
use crate::edit::insert_newline_above;
use crate::edit::insert_newline_below;

/// Set the editor's mode.
fn set_editor_mode<M: Mode<Widget = Editor>>(ctx: &mut CtxMut<'_, Of<Editor>>) {
    let editor = ctx.handle();
    ctx.set_mode::<M>(editor);
}

/// Drop back to normal mode if the focused editor is in select mode.
/// Like helix, edits such as deleting the selection leave select mode.
pub(crate) fn exit_select_mode_if_active(ctx: &mut CtxMut<'_, Of<Editor>>) {
    if ctx.mode() == ModeId::of::<EditorSelect>() {
        set_editor_mode::<EditorNormal>(ctx);
    }
}

editor_action!(
    InsertBeforeSelection,
    "keydo_helix_movement.insert_before_selection",
    "Insert Before Selection",
    "Enter insert mode before the selection.",
    "Modes",
    |editor, ctx| {
        editor.set_selection(
            editor.document().selection().clone().transform(|range| Range::point(range.from())),
        );
        set_editor_mode::<EditorInsert>(ctx);
    }
);

editor_action!(
    AppendAfterSelection,
    "keydo_helix_movement.append_after_selection",
    "Append After Selection",
    "Enter insert mode after the selection.",
    "Modes",
    |editor, ctx| {
        let selection =
            editor.document().selection().clone().transform(|range| Range::point(range.to()));
        editor.set_selection(selection);
        set_editor_mode::<EditorInsert>(ctx);
    }
);

editor_action!(
    InsertAtLineStart,
    "keydo_helix_movement.insert_at_line_start",
    "Insert at Line Start",
    "Enter insert mode at the first non-whitespace character of each selected line, indenting \
     an empty one.",
    "Modes",
    |editor, ctx| {
        editor.insert_with_indent(LineEdge::Start, &ctx.config().editor, ctx.runtime());
        set_editor_mode::<EditorInsert>(ctx);
    }
);

editor_action!(
    AppendAtLineEnd,
    "keydo_helix_movement.append_at_line_end",
    "Append at Line End",
    "Enter insert mode one past the last character of each selected line, indenting an empty \
     one.",
    "Modes",
    |editor, ctx| {
        editor.insert_with_indent(LineEdge::End, &ctx.config().editor, ctx.runtime());
        set_editor_mode::<EditorInsert>(ctx);
    }
);

editor_action!(
    ChangeSelection,
    "keydo_helix_movement.change_selection",
    "Change Selection",
    "Delete the selection into the yank register and enter insert mode, on an indented line \
     in place of whole lines.",
    "Modes",
    |editor, ctx| {
        yank_into_register(editor, &mut ctx.global_mut());
        editor.change_selection(&ctx.config().editor, ctx.runtime());
        set_editor_mode::<EditorInsert>(ctx);
    }
);

editor_action!(
    ChangeSelectionWithoutYanking,
    "keydo_helix_movement.change_selection_without_yanking",
    "Change Selection Without Yanking",
    "Delete the selection and enter insert mode, on an indented line in place of whole lines, \
     leaving the yank register untouched.",
    "Modes",
    |editor, ctx| {
        editor.change_selection(&ctx.config().editor, ctx.runtime());
        set_editor_mode::<EditorInsert>(ctx);
    }
);

editor_action!(
    OpenLineBelow,
    "keydo_helix_movement.open_line_below",
    "Open Line Below",
    "Open the count prefix of indented lines below each selected line and enter insert mode.",
    "Modes",
    |editor, ctx| {
        let lines = count(ctx.read_only());
        editor.open_line_below(lines, &ctx.config().editor, ctx.runtime());
        set_editor_mode::<EditorInsert>(ctx);
    }
);

editor_action!(
    OpenLineAbove,
    "keydo_helix_movement.open_line_above",
    "Open Line Above",
    "Open the count prefix of indented lines above each selected line and enter insert mode.",
    "Modes",
    |editor, ctx| {
        let lines = count(ctx.read_only());
        editor.open_line_above(lines, &ctx.config().editor, ctx.runtime());
        set_editor_mode::<EditorInsert>(ctx);
    }
);

editor_action!(
    InsertNewlineBelow,
    "keydo_helix_movement.insert_newline_below",
    "Insert Newline Below",
    "Insert a blank line below the cursor's line without moving the cursor.",
    "Editing",
    |editor, ctx| {
        insert_newline_below(editor, ctx.runtime());
        exit_select_mode_if_active(ctx);
    }
);

editor_action!(
    InsertNewlineAbove,
    "keydo_helix_movement.insert_newline_above",
    "Insert Newline Above",
    "Insert a blank line above the cursor's line without moving the cursor.",
    "Editing",
    |editor, ctx| {
        insert_newline_above(editor, ctx.runtime());
        exit_select_mode_if_active(ctx);
    }
);

editor_action!(
    ExitInsertMode,
    "keydo_helix_movement.exit_insert_mode",
    "Exit Insert Mode",
    "Return to normal mode.",
    "Modes",
    |editor, ctx| {
        // Like helix, leaving insert mode moves the cursor one grapheme left,
        // without crossing the start of the line.
        let selection = {
            let buffer_guard = editor.document().buffer().read();
            let slice = buffer_guard.rope().slice(..);
            editor.document().selection().clone().transform(|range| {
                let pos = range.cursor(slice);
                let line_start = slice.line_to_char(slice.char_to_line(pos));
                Range::point(prev_grapheme_boundary(slice, pos).max(line_start))
            })
        };
        editor.set_selection(selection);
        set_editor_mode::<EditorNormal>(ctx);
    }
);

editor_action!(
    EnterSelectMode,
    "keydo_helix_movement.enter_select_mode",
    "Enter Select Mode",
    "Enter select mode: movements extend the selection.",
    "Modes",
    |_editor, ctx| set_editor_mode::<EditorSelect>(ctx)
);

editor_action!(
    ExitSelectMode,
    "keydo_helix_movement.exit_select_mode",
    "Exit Select Mode",
    "Return to normal mode, keeping the selection.",
    "Modes",
    |_editor, ctx| set_editor_mode::<EditorNormal>(ctx)
);
