//! Joining lines.

use keydo_core::history::RevisionId;
use keydo_core::transaction::Assoc;
use keydo_core::tui::widget::editor::Editor;

use crate::block::at_column;
use crate::carets::with_text;
use crate::change::Made;
use crate::edit::Edit;
use crate::edit::apply;
use crate::edit::block::collapse;
use crate::edit::group;
use crate::engine::EditorCtx;
use crate::engine::finish_at;
use crate::state::Caret;
use crate::visual::Selected;

/// Joins each run of lines, dropping indentation and, `with_space`, putting a space between.
pub(crate) fn join(
    editor: &mut Editor,
    ctx: &mut EditorCtx<'_>,
    runs: &[(usize, usize)],
    with_space: bool,
    primary: usize,
) {
    if runs.is_empty() {
        return;
    }
    let mut edits: Vec<Edit> = Vec::new();
    let mut joints = Vec::new();
    with_text(editor, |text| {
        let mut joined_to = None;
        for &(first, last) in runs {
            let mut joint = None;
            let mut has_text = !text.is_empty_line(first);
            for line in first.max(joined_to.unwrap_or(first))..last {
                let end = text.line_end(line);
                let next = line + 1;
                let start = if with_space { text.indent_end(next) } else { text.line_start(next) };
                let before = edits.last().map_or(0, |(_, end, _)| *end).max(text.line_start(first));
                let last_char = (end > before).then(|| text.char(text.prev(end))).flatten();
                let space = with_space
                    && has_text
                    && !matches!(last_char, Some(' ' | '\t'))
                    && !matches!(text.char(start), None | Some(')'));
                has_text |= start < text.line_end(next);
                joint = Some(end);
                edits.push((end, start, space.then(|| " ".into())));
            }
            joined_to = Some(last);
            joints.extend(joint);
        }
    });
    let cursors = apply(editor, ctx, edits, &joints, Assoc::Before);
    finish_at(editor, ctx, cursors, primary);
}

/// Joins the lines of a visual selection.
pub(crate) fn join_selection(
    editor: &mut Editor,
    ctx: &mut EditorCtx<'_>,
    selected: Selected,
    with_space: bool,
    undo_to: RevisionId,
) -> Made {
    let blockwise = matches!(selected, Selected::Block(_));
    if blockwise {
        // So that undoing it leaves one cursor.
        collapse(editor, None);
    }
    let (runs, starts, primary): (Vec<_>, Vec<_>, _) = with_text(editor, |text| match selected {
        Selected::Block(block) => {
            let start = at_column(text, block.first, block.left, block.tab_width).0;
            (vec![(block.first, block.last)], vec![start], 0)
        }
        Selected::Carets(carets, _) => {
            let run = |caret: &Caret| (text.line_of(caret.from()), text.line_of(caret.to()));
            let starts = carets.all.iter().map(|caret| caret.from()).collect();
            (carets.all.iter().map(run).collect(), starts, carets.primary)
        }
    });
    let last_line = with_text(editor, |text| text.last_line());
    let runs: Vec<_> = runs
        .into_iter()
        .map(|(first, last)| (first, last.max(first + 1)))
        .filter(|(_, last)| *last <= last_line)
        .collect();
    if runs.is_empty() {
        finish_at(editor, ctx, starts, primary);
        return Made::Changed;
    }
    join(editor, ctx, &runs, with_space, primary);
    group(editor, undo_to, blockwise);
    Made::Changed
}
