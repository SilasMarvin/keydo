//! Pasting a register.

use keydo_core::line_ending::normalize_line_endings;
use keydo_core::transaction::Assoc;
use keydo_core::tui::widget::editor::Editor;

use crate::carets::Shape;
use crate::carets::with_text;
use crate::edit::Edit;
use crate::edit::apply;
use crate::edit::block;
use crate::edit::block::beside;
use crate::edit::block::paste_block;
use crate::edit::block::selected_block;
use crate::edit::group;
use crate::edit::operate::Taken;
use crate::edit::operate::selected;
use crate::edit::operate::takes_nothing;
use crate::edit::registers::read_register;
use crate::edit::registers::store;
use crate::engine::EditorCtx;
use crate::engine::finish_at;
use crate::engine::revision;
use crate::engine::take_pending;
use crate::object::Span;
use crate::register::Yanked;
use crate::visual::remember_visual;
use crate::visual::size_of;

/// Inserts a register beside each cursor, giving where the cursors go.
pub(crate) fn paste(
    editor: &mut Editor,
    ctx: &EditorCtx<'_>,
    yanked: &Yanked,
    count: usize,
    before: bool,
    cursors: &[usize],
) -> Vec<usize> {
    let line_ending = editor.document().buffer().read().line_ending();
    let values: Vec<String> = (0..cursors.len())
        .map(|index| {
            let value = yanked.for_cursor(index, cursors.len());
            normalize_line_endings(&value, line_ending).repeat(count)
        })
        .collect();
    // Below a last line without a terminator, the pasted lines bring one ahead of them.
    let bring_endings: Vec<bool> = with_text(editor, |text| {
        let brings = |from: &usize| {
            let line = text.line_of(*from);
            yanked.linewise && !before && text.next_line_start(line) == text.line_end(line)
        };
        cursors.iter().map(brings).collect()
    });
    let edits: Vec<Edit> = with_text(editor, |text| {
        let edit = |((from, value), brings_ending): ((&usize, &String), &bool)| {
            let line = text.line_of(*from);
            if !yanked.linewise {
                let after = !before && !text.is_line_end(*from);
                let at = if after { text.next(*from) } else { *from };
                return (at, at, Some(value.as_str().into()));
            }
            let at = if before { text.line_start(line) } else { text.next_line_start(line) };
            if *brings_ending {
                let ending = line_ending.as_str();
                let lines = value.strip_suffix(ending).unwrap_or(value);
                return (at, at, Some(format!("{ending}{lines}").into()));
            }
            (at, at, Some(value.as_str().into()))
        };
        cursors.iter().zip(&values).zip(&bring_endings).map(edit).collect()
    });
    let starts: Vec<_> = edits.iter().map(|(start, ..)| *start).collect();
    let landed = apply(editor, ctx, edits, &starts, Assoc::Before);
    with_text(editor, |text| {
        let cursor = |((start, value), brings_ending): ((&usize, &String), &bool)| {
            if yanked.linewise {
                let line = text.slice().char_to_line(*start);
                return text.first_non_blank(line + usize::from(*brings_ending));
            }
            if value.contains('\n') || value.is_empty() {
                *start
            } else {
                text.prev(start + value.chars().count())
            }
        };
        landed.iter().zip(&values).zip(&bring_endings).map(cursor).collect()
    })
}

/// Pastes a register over a visual selection, whose text goes to the unnamed register unless
/// `keeps` it.
pub(crate) fn paste_over(editor: &mut Editor, ctx: &mut EditorCtx<'_>, keeps: bool) {
    let undo_to = revision(editor);
    let pending = take_pending(ctx);
    let shape = Shape::of(ctx.mode());
    let Some(yanked) = read_register(ctx, pending.register) else { return };
    if shape == Shape::Block || (yanked.blockwise && shape == Shape::Chars) {
        paste_over_as_block(editor, ctx, &yanked, pending.count.unwrap_or(1), keeps);
        return;
    }
    let carets = remember_visual(editor, ctx);
    let taken = selected(editor, ctx, &carets, shape);
    let target = size_of(editor, ctx, &carets, shape);
    if !keeps && taken.iter().any(|taken| taken.span.start < taken.span.end) {
        store(editor, ctx, None, &taken, Some(target), false);
    }
    let line_ending = editor.document().buffer().read().line_ending();
    let ending = line_ending.as_str();
    let cursors = taken.len();
    let mut texts = Vec::new();
    let edits: Vec<Edit> = with_text(editor, |text| {
        let mut edits = Vec::new();
        for (index, taken) in taken.iter().enumerate() {
            let value = yanked.for_cursor(index, cursors);
            let mut value =
                normalize_line_endings(&value, line_ending).repeat(pending.count.unwrap_or(1));
            let Span { start, end, linewise } = taken.span;
            let terminated = end > start && text.string(text.prev(end), end).ends_with('\n');
            match (linewise, yanked.linewise) {
                (true, false) if terminated => value.push_str(ending),
                (true, true) if !terminated => {
                    value.truncate(value.len() - ending.len());
                }
                (false, true) => value.insert_str(0, ending),
                _ => {}
            }
            texts.push(value.clone());
            edits.push((start, end, Some(value.into())));
        }
        edits
    });
    let starts: Vec<_> = edits.iter().map(|(start, ..)| *start).collect();
    let landed = apply(editor, ctx, edits, &starts, Assoc::Before);
    let cursors: Vec<_> = with_text(editor, |text| {
        let cursor = |((start, value), taken): ((&usize, &String), &Taken)| {
            if yanked.linewise {
                let line = text.slice().char_to_line(*start);
                return text.first_non_blank(line + usize::from(!taken.span.linewise));
            }
            if taken.span.linewise || value.contains('\n') || value.is_empty() {
                *start
            } else {
                text.prev(start + value.chars().count())
            }
        };
        landed.iter().zip(&texts).zip(&taken).map(cursor).collect()
    });
    finish_at(editor, ctx, cursors, carets.primary);
    group(editor, undo_to, false);
}

/// [`paste_over`] where the selection or the register is a block. Text within a line goes to
/// every line of a block selected.
fn paste_over_as_block(
    editor: &mut Editor,
    ctx: &mut EditorCtx<'_>,
    yanked: &Yanked,
    count: usize,
    keeps: bool,
) {
    let undo_to = revision(editor);
    let shape = Shape::of(ctx.mode());
    let carets = remember_visual(editor, ctx);
    let target = size_of(editor, ctx, &carets, shape);
    let block = (shape == Shape::Block).then(|| selected_block(editor, ctx, &carets));
    let taken = match block {
        Some(block) => block::taken(editor, ctx, block),
        None => selected(editor, ctx, &carets, shape),
    };
    if !keeps && !takes_nothing(&taken, shape == Shape::Block) {
        store(editor, ctx, None, &taken, Some(target), shape == Shape::Block);
    }
    let edits = taken.iter().map(|taken| (taken.span.start, taken.span.end, None)).collect();
    let starts: Vec<_> = taken.iter().map(|taken| taken.span.start).collect();
    let starts = apply(editor, ctx, edits, &starts, Assoc::Before);
    let cursor = match block {
        _ if yanked.blockwise => {
            let at = beside(editor, ctx, starts[0], true);
            paste_block(editor, ctx, yanked, count, at)
        }
        Some(block) if yanked.linewise => {
            let below = with_text(editor, |text| text.line_start(block.last));
            paste(editor, ctx, yanked, count, false, &[below])[0]
        }
        _ if yanked.text().contains('\n') => {
            paste(editor, ctx, yanked, count, true, &starts[..1])[0]
        }
        _ => {
            let value = yanked.text().repeat(count);
            // A line that ends before the block gets nothing.
            let reached = starts.iter().zip(&taken).filter(|(_, taken)| taken.missing == 0);
            let at: Vec<_> = reached.map(|(start, _)| *start).collect();
            let edits = at.iter().map(|at| (*at, *at, Some(value.as_str().into()))).collect();
            let landed = apply(editor, ctx, edits, &starts[..1], Assoc::Before)[0];
            let pasted = if taken[0].missing == 0 { value.chars().count() } else { 0 };
            landed + pasted.saturating_sub(1)
        }
    };
    finish_at(editor, ctx, [cursor], 0);
    group(editor, undo_to, true);
}
