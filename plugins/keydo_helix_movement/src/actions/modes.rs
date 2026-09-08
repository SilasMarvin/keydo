//! Mode-change actions: entering and leaving insert and select mode.

use keydo_clipboard::yank_into_register;
use keydo_core::graphemes::next_grapheme_boundary;
use keydo_core::graphemes::prev_grapheme_boundary;
use keydo_core::mode::Mode;
use keydo_core::mode::ModeId;
use keydo_core::movement::Movement;
use keydo_core::plugin::PluginResult;
use keydo_core::selection::Range;
use keydo_core::tui::widget::editor::Editor;

use super::editor_action;
use crate::EditorInsert;
use crate::EditorNormal;
use crate::EditorSelect;

/// Set the focused editor widget's mode.
fn set_editor_mode(
    ctx: &mut dyn keydo_core::context::ExecutionContext,
    mode: ModeId,
) -> PluginResult {
    let Some(active) = ctx.window().focused_widget().typed::<Editor>() else {
        return Ok(());
    };
    ctx.window().set_mode(active.handle, mode)?;
    Ok(())
}

/// Drop back to normal mode if the focused editor is in select mode.
/// Like helix, edits such as deleting the selection leave select mode.
pub(crate) fn exit_select_mode_if_active(
    ctx: &mut dyn keydo_core::context::ExecutionContext,
) -> PluginResult {
    let Some(active) = ctx.window().focused_widget().typed::<Editor>() else {
        return Ok(());
    };
    if active.mode == EditorSelect::ID.into() {
        ctx.window().set_mode(active.handle, EditorNormal::ID.into())?;
    }
    Ok(())
}

editor_action!(
    InsertBefore,
    "keydo_helix_movement.insert_before",
    "Insert Before",
    "Enter insert mode before the selection.",
    "Modes",
    |editor, ctx| {
        editor.set_selection(
            editor.document.selection().clone().transform(|range| Range::point(range.from())),
        );
        set_editor_mode(ctx, EditorInsert::ID.into())?;
    }
);

editor_action!(
    AppendAfter,
    "keydo_helix_movement.append_after",
    "Append After",
    "Enter insert mode after the selection.",
    "Modes",
    |editor, ctx| {
        let selection = {
            let buffer_guard = editor.document.buffer.read();
            let slice = buffer_guard.rope.slice(..);
            editor.document.selection().clone().transform(|range| {
                // For a bare cursor, "after" means past the grapheme under it.
                let pos = if range.is_empty() {
                    next_grapheme_boundary(slice, range.from())
                } else {
                    range.to()
                };
                Range::point(pos)
            })
        };
        editor.set_selection(selection);
        set_editor_mode(ctx, EditorInsert::ID.into())?;
    }
);

editor_action!(
    InsertAtLineStart,
    "keydo_helix_movement.insert_at_line_start",
    "Insert at Line Start",
    "Enter insert mode at the first non-whitespace character of each selected line.",
    "Modes",
    |editor, ctx| {
        editor.goto_first_nonwhitespace(Movement::Move);
        set_editor_mode(ctx, EditorInsert::ID.into())?;
    }
);

editor_action!(
    AppendAtLineEnd,
    "keydo_helix_movement.append_at_line_end",
    "Append at Line End",
    "Enter insert mode one past the last character of each selected line.",
    "Modes",
    |editor, ctx| {
        editor.goto_line_end_newline(Movement::Move);
        set_editor_mode(ctx, EditorInsert::ID.into())?;
    }
);

editor_action!(
    ChangeSelection,
    "keydo_helix_movement.change_selection",
    "Change Selection",
    "Delete the selection into the yank register and enter insert mode.",
    "Modes",
    |editor, ctx| {
        yank_into_register(editor, ctx);
        editor.delete_selection(ctx.runtime());
        set_editor_mode(ctx, EditorInsert::ID.into())?;
    }
);

editor_action!(
    ChangeSelectionNoYank,
    "keydo_helix_movement.change_selection_no_yank",
    "Change Selection Without Yanking",
    "Delete the selection and enter insert mode, leaving the yank register untouched.",
    "Modes",
    |editor, ctx| {
        editor.delete_selection(ctx.runtime());
        set_editor_mode(ctx, EditorInsert::ID.into())?;
    }
);

editor_action!(
    OpenBelow,
    "keydo_helix_movement.open_below",
    "Open Line Below",
    "Insert a new line below the cursor and enter insert mode.",
    "Modes",
    |editor, ctx| {
        editor.open_line_below(ctx.runtime());
        set_editor_mode(ctx, EditorInsert::ID.into())?;
    }
);

editor_action!(
    OpenAbove,
    "keydo_helix_movement.open_above",
    "Open Line Above",
    "Insert a new line above the cursor and enter insert mode.",
    "Modes",
    |editor, ctx| {
        editor.open_line_above(ctx.runtime());
        set_editor_mode(ctx, EditorInsert::ID.into())?;
    }
);

editor_action!(
    InsertNewlineBelow,
    "keydo_helix_movement.insert_newline_below",
    "Insert Newline Below",
    "Insert a blank line below the cursor's line without moving the cursor.",
    "Modes",
    |editor, ctx| {
        editor.insert_newline_below(ctx.runtime());
        exit_select_mode_if_active(ctx)?;
    }
);

editor_action!(
    InsertNewlineAbove,
    "keydo_helix_movement.insert_newline_above",
    "Insert Newline Above",
    "Insert a blank line above the cursor's line without moving the cursor.",
    "Modes",
    |editor, ctx| {
        editor.insert_newline_above(ctx.runtime());
        exit_select_mode_if_active(ctx)?;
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
            let buffer_guard = editor.document.buffer.read();
            let slice = buffer_guard.rope.slice(..);
            editor.document.selection().clone().transform(|range| {
                let pos = range.cursor(slice);
                let line_start = slice.line_to_char(slice.char_to_line(pos));
                Range::point(prev_grapheme_boundary(slice, pos).max(line_start))
            })
        };
        editor.set_selection(selection);
        set_editor_mode(ctx, EditorNormal::ID.into())?;
    }
);

editor_action!(
    EnterSelectMode,
    "keydo_helix_movement.enter_select_mode",
    "Enter Select Mode",
    "Enter select mode: movements extend the selection.",
    "Modes",
    |_editor, ctx| set_editor_mode(ctx, EditorSelect::ID.into())?
);

editor_action!(
    ExitSelectMode,
    "keydo_helix_movement.exit_select_mode",
    "Exit Select Mode",
    "Return to normal mode, keeping the selection.",
    "Modes",
    |_editor, ctx| set_editor_mode(ctx, EditorNormal::ID.into())?
);
