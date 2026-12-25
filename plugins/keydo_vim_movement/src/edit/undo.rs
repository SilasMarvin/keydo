//! Undoing and redoing a command at a time, however many revisions it made.

use keydo_core::extensions::Extensible;
use keydo_core::history::RevisionId;
use keydo_core::selection::Range;
use keydo_core::tui::widget::editor::Editor;

use crate::edit::block::collapse;
use crate::engine::EditorCtx;
use crate::engine::revision;
use crate::engine::take_pending;
use crate::state::UndoGroup;
use crate::state::UndoGroups;

pub(crate) fn undo(editor: &mut Editor, ctx: &mut EditorCtx<'_>) {
    let count = take_pending(ctx).count.unwrap_or(1);
    for _ in 0..count {
        let group = group_at(editor, UndoGroups::ending_at);
        while editor.undo(ctx.runtime()) {
            if group.is_none_or(|group| revision(editor) == group.from) {
                break;
            }
        }
        settle_cursors(editor, group);
    }
}

pub(crate) fn redo(editor: &mut Editor, ctx: &mut EditorCtx<'_>) {
    let count = take_pending(ctx).count.unwrap_or(1);
    for _ in 0..count {
        let group = group_at(editor, UndoGroups::starting_at);
        let mut steps = 0;
        while editor.redo(ctx.runtime()) {
            steps += 1;
            if group.is_none_or(|group| revision(editor) == group.to) {
                steps = 0;
                break;
            }
        }
        // An edit made since, by another plugin, is what there is to redo.
        for _ in 1..steps {
            editor.undo(ctx.runtime());
        }
        settle_cursors(editor, group);
    }
}

/// The group `find` has for the buffer's current revision.
fn group_at(
    editor: &Editor,
    find: impl FnOnce(&UndoGroups, RevisionId) -> Option<UndoGroup>,
) -> Option<UndoGroup> {
    let buffer = editor.document().buffer().read();
    find(buffer.extensions().get()?, buffer.history().current_revision())
}

/// Leaves the cursors for the next command, one of them after a block's change.
fn settle_cursors(editor: &mut Editor, group: Option<UndoGroup>) {
    if group.is_some_and(|group| group.blockwise) {
        collapse(editor, None);
    }
    // The column `j` was going down belongs to where the cursor was before the undo.
    let selection = editor.document().selection().clone();
    editor.set_selection(selection.transform(|range| Range { old_visual_position: None, ..range }));
}
