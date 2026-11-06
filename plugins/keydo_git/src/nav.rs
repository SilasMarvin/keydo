//! Hunk navigation and reset. All operate on the focused [`Editor`] and the cached
//! per-buffer hunks; reset is a plain buffer edit (revert lines to the base), not a git
//! write — the live diff pipeline recomputes hunks off the resulting edit.

use keydo_core::Tendril;
use keydo_core::action::KeydoAction;
use keydo_core::action::WidgetActionOutcome;
use keydo_core::action::WidgetActionResult;
use keydo_core::action::WidgetTarget;
use keydo_core::context::ExecutionContext;
use keydo_core::extensions::Extensible;
use keydo_core::movement::Movement;
use keydo_core::register_widget_action_in;
use keydo_core::transaction::Transaction;
use keydo_core::tui::widget::WidgetId;
use keydo_core::tui::widget::document::ViewAlign;
use keydo_core::tui::widget::editor::Editor;

use crate::diff::DiffHunk;
use crate::diff::HunkKind;
use crate::state::GitState;

/// The document line a hunk anchors to for navigation — the first changed (or, for a pure
/// deletion, the gap) line.
fn hunk_line(hunk: &DiffHunk) -> usize {
    hunk.new_lines.start
}

/// The hunk touching `line`, matching the gutter-sign convention (modified/added ranges
/// contain the line; a deletion is anchored on the line just below the removed text).
fn hunk_at(hunks: &[DiffHunk], line: usize) -> Option<&DiffHunk> {
    hunks.iter().find(|hunk| match hunk.kind {
        HunkKind::Deleted => hunk.new_lines.start == line,
        _ => hunk.new_lines.contains(&line),
    })
}

/// Read the cached hunks and the cursor's document line in one lock.
fn hunks_and_cursor(editor: &Editor) -> (Vec<DiffHunk>, usize) {
    let guard = editor.document.buffer.read();
    let hunks = guard.extensions().get::<GitState>().map(|s| s.hunks.clone()).unwrap_or_default();
    let slice = guard.rope.slice(..);
    let cursor_line = slice.char_to_line(editor.document.selection().primary().cursor(slice));
    (hunks, cursor_line)
}

/// Jump the cursor to `doc_line` (0-based) and recenter the viewport.
fn jump_to(editor: &mut Editor, doc_line: usize) {
    editor.goto_line(doc_line + 1, Movement::Move); // goto_line is 1-based
    editor.align_view(ViewAlign::Center);
}

pub struct NextHunk;

impl KeydoAction for NextHunk {
    const ID: &'static str = "keydo_git.next_hunk";
    const TITLE: &'static str = "Next Hunk";
    const DESCRIPTION: &'static str = "Jump to the next changed hunk in the focused editor.";
    const CATEGORY: &'static str = "Git";
    type Params = ();
    type Target = WidgetTarget<Editor>;
}

register_widget_action_in!(NextHunk, *, next_hunk);

fn next_hunk(
    editor: &mut Editor,
    _widget_id: WidgetId,
    _payload: &(),
    ctx: &mut dyn ExecutionContext,
) -> WidgetActionResult<Editor> {
    let (hunks, cursor) = hunks_and_cursor(editor);
    // First hunk below the cursor, wrapping to the first hunk overall.
    let target = hunks
        .iter()
        .map(hunk_line)
        .filter(|line| *line > cursor)
        .min()
        .or_else(|| hunks.iter().map(hunk_line).min());
    if let Some(line) = target {
        keydo_jump_list::jump(ctx, editor, |editor| jump_to(editor, line));
    }
    Ok(WidgetActionOutcome::Done)
}

pub struct PrevHunk;

impl KeydoAction for PrevHunk {
    const ID: &'static str = "keydo_git.prev_hunk";
    const TITLE: &'static str = "Previous Hunk";
    const DESCRIPTION: &'static str = "Jump to the previous changed hunk in the focused editor.";
    const CATEGORY: &'static str = "Git";
    type Params = ();
    type Target = WidgetTarget<Editor>;
}

register_widget_action_in!(PrevHunk, *, prev_hunk);

fn prev_hunk(
    editor: &mut Editor,
    _widget_id: WidgetId,
    _payload: &(),
    ctx: &mut dyn ExecutionContext,
) -> WidgetActionResult<Editor> {
    let (hunks, cursor) = hunks_and_cursor(editor);
    // Last hunk above the cursor, wrapping to the last hunk overall.
    let target = hunks
        .iter()
        .map(hunk_line)
        .filter(|line| *line < cursor)
        .max()
        .or_else(|| hunks.iter().map(hunk_line).max());
    if let Some(line) = target {
        keydo_jump_list::jump(ctx, editor, |editor| jump_to(editor, line));
    }
    Ok(WidgetActionOutcome::Done)
}

pub struct ResetHunk;

impl KeydoAction for ResetHunk {
    const ID: &'static str = "keydo_git.reset_hunk";
    const TITLE: &'static str = "Reset Hunk";
    const DESCRIPTION: &'static str =
        "Revert the hunk under the cursor to its base version (a buffer edit; not staged).";
    const CATEGORY: &'static str = "Git";
    type Params = ();
    type Target = WidgetTarget<Editor>;
}

register_widget_action_in!(ResetHunk, *, reset_hunk);

fn reset_hunk(
    editor: &mut Editor,
    _widget_id: WidgetId,
    _payload: &(),
    ctx: &mut dyn ExecutionContext,
) -> WidgetActionResult<Editor> {
    // Build the reverting transaction under a read lock, then apply it after dropping the
    // lock (`apply_change` takes a write lock internally). `Transaction::change` owns its
    // changeset, so it outlives the borrow of the rope.
    let txn = {
        let guard = editor.document.buffer.read();
        let hunks =
            guard.extensions().get::<GitState>().map(|s| s.hunks.clone()).unwrap_or_default();
        let slice = guard.rope.slice(..);
        let cursor = slice.char_to_line(editor.document.selection().primary().cursor(slice));
        match hunk_at(&hunks, cursor) {
            None => None,
            Some(hunk) => {
                let len_lines = guard.rope.len_lines();
                let start = guard.rope.line_to_char(hunk.new_lines.start.min(len_lines));
                let end = guard.rope.line_to_char(hunk.new_lines.end.min(len_lines));
                let line_ending = guard.line_ending.as_str();
                let replacement: String =
                    hunk.removed.iter().map(|line| format!("{line}{line_ending}")).collect();
                let change = (
                    start,
                    end,
                    (!replacement.is_empty()).then(|| Tendril::from(replacement.as_str())),
                );
                Some(Transaction::change(&guard.rope, std::iter::once(change)))
            }
        }
    };
    let Some(txn) = txn else {
        return Ok(WidgetActionOutcome::Done);
    };
    editor.apply_change(txn, ctx.runtime());
    Ok(WidgetActionOutcome::Done)
}
