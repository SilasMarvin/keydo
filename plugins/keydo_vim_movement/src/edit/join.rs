//! Joining lines.

use keydo_core::transaction::Assoc;
use keydo_core::tui::widget::editor::Editor;

use crate::carets::Shape;
use crate::carets::with_text;
use crate::change::Change;
use crate::change::ChangeKind;
use crate::edit::Edit;
use crate::edit::apply;
use crate::edit::block::collapse;
use crate::edit::finish;
use crate::engine::EditorCtx;
use crate::engine::finish_at;
use crate::engine::revision;
use crate::engine::take_pending;
use crate::operator::Target;
use crate::state::Caret;
use crate::visual::remember_visual;
use crate::visual::size_of;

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
pub(crate) fn join_selection(editor: &mut Editor, ctx: &mut EditorCtx<'_>, with_space: bool) {
    let undo_to = revision(editor);
    take_pending(ctx);
    let shape = Shape::of(ctx.mode());
    let carets = remember_visual(editor, ctx);
    let size = size_of(editor, ctx, &carets, shape);
    if shape == Shape::Block {
        // So that undoing it leaves one cursor.
        collapse(editor, None);
    }
    let runs: Vec<_> = with_text(editor, |text| {
        let run = |caret: &Caret| {
            let (first, last) = (text.line_of(caret.from()), text.line_of(caret.to()));
            let last = last.max(first + 1);
            (last <= text.last_line()).then_some((first, last))
        };
        carets.all.iter().filter_map(run).collect()
    });
    let count = match size {
        Target::Selected { lines, .. } => Some(lines),
        Target::Block(size) => Some(size.lines),
        _ => None,
    };
    let kind = ChangeKind::Join { with_space };
    if runs.is_empty() {
        finish_at(editor, ctx, carets.all.iter().map(|caret| caret.from()), carets.primary);
    } else {
        join(editor, ctx, &runs, with_space, carets.primary);
    }
    finish(editor, ctx, Change { kind, count, register: None, typed: None }, undo_to);
}
