//! Mode-change actions: entering and leaving insert and select mode.

use keydo_core::action::Action;
use keydo_core::action::WidgetActionOutcome;
use keydo_core::action::WidgetTarget;
use keydo_core::context::CtxMut;
use keydo_core::context::Of;
use keydo_core::indent::LineEdge;
use keydo_core::mode::Mode;
use keydo_core::mode::ModeId;
use keydo_core::register_action;
use keydo_core::tui::widget::editor::Editor;

use super::count;
use super::editor_action;
use crate::EditorNormal;
use crate::EditorSelect;
use crate::last_insert::InsertEntry;
use crate::last_insert::enter_insert;
use crate::last_insert::finish_insert;
use crate::last_insert::leave_insert;
use crate::last_insert::repeat_insert;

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
    |editor, ctx| enter_insert(editor, ctx, InsertEntry::BeforeSelection)
);

editor_action!(
    AppendAfterSelection,
    "keydo_helix_movement.append_after_selection",
    "Append After Selection",
    "Enter insert mode after the selection.",
    "Modes",
    |editor, ctx| enter_insert(editor, ctx, InsertEntry::AfterSelection)
);

editor_action!(
    InsertAtLineStart,
    "keydo_helix_movement.insert_at_line_start",
    "Insert at Line Start",
    "Enter insert mode at the first non-whitespace character of each selected line, indenting \
     an empty one.",
    "Modes",
    |editor, ctx| enter_insert(editor, ctx, InsertEntry::LineEdge(LineEdge::Start))
);

editor_action!(
    AppendAtLineEnd,
    "keydo_helix_movement.append_at_line_end",
    "Append at Line End",
    "Enter insert mode one past the last character of each selected line, indenting an empty \
     one.",
    "Modes",
    |editor, ctx| enter_insert(editor, ctx, InsertEntry::LineEdge(LineEdge::End))
);

editor_action!(
    ChangeSelection,
    "keydo_helix_movement.change_selection",
    "Change Selection",
    "Delete the selection into the yank register and enter insert mode, on an indented line \
     in place of whole lines.",
    "Modes",
    |editor, ctx| enter_insert(editor, ctx, InsertEntry::Change { yanks: true })
);

editor_action!(
    ChangeSelectionWithoutYanking,
    "keydo_helix_movement.change_selection_without_yanking",
    "Change Selection Without Yanking",
    "Delete the selection and enter insert mode, on an indented line in place of whole lines, \
     leaving the yank register untouched.",
    "Modes",
    |editor, ctx| enter_insert(editor, ctx, InsertEntry::Change { yanks: false })
);

editor_action!(
    OpenLineBelow,
    "keydo_helix_movement.open_line_below",
    "Open Line Below",
    "Open the count prefix of indented lines below each selected line and enter insert mode.",
    "Modes",
    |editor, ctx| enter_insert(editor, ctx, InsertEntry::LineBelow)
);

editor_action!(
    OpenLineAbove,
    "keydo_helix_movement.open_line_above",
    "Open Line Above",
    "Open the count prefix of indented lines above each selected line and enter insert mode.",
    "Modes",
    |editor, ctx| enter_insert(editor, ctx, InsertEntry::LineAbove)
);

editor_action!(
    InsertNewlineBelow,
    "keydo_helix_movement.insert_newline_below",
    "Insert Newline Below",
    "Insert a blank line below the cursor's line without moving the cursor.",
    "Editing",
    |editor, ctx| {
        editor.insert_newline_below(ctx.runtime());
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
        editor.insert_newline_above(ctx.runtime());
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
        leave_insert(editor, ctx);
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

editor_action!(
    RepeatLastInsert,
    "keydo_helix_movement.repeat_last_insert",
    "Repeat Last Insert",
    "Make the last insert again, with the key that started it, the count prefix times.",
    "Editing",
    |editor, ctx| {
        let times = count(ctx.read_only());
        repeat_insert(editor, ctx, times);
        exit_select_mode_if_active(ctx);
    }
);

/// Keeps what was inserted for [`RepeatLastInsert`]. Only the plugin itself sends it.
pub(crate) struct FinishInsert;

impl Action for FinishInsert {
    const ID: &'static str = "keydo_helix_movement.finish_insert";
    const TITLE: &'static str = "Finish Insert";
    const DESCRIPTION: &'static str = "Keep what was inserted, for it to be repeated.";
    const CATEGORY: &'static str = "Modes";
    const SEARCHABLE: bool = false;
    type Params = ();
    type Target = WidgetTarget<Editor>;
}

fn on_finish_insert(
    editor: &mut Editor,
    _: &(),
    ctx: &mut CtxMut<'_, Of<Editor>>,
) -> anyhow::Result<WidgetActionOutcome<Editor>> {
    finish_insert(editor, ctx);
    Ok(WidgetActionOutcome::done())
}

register_action!(FinishInsert, in *, on_finish_insert);
