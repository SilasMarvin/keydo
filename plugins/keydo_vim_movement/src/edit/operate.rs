//! Applying an operator to the text it takes.

use keydo_core::history::RevisionId;
use keydo_core::notification::Notification;
use keydo_core::notification::UserNotification;
use keydo_core::selection::Range;
use keydo_core::selection::Selection;
use keydo_core::transaction::Assoc;
use keydo_core::tui::widget::editor::Editor;

use crate::block::char_at_column;
use crate::block::column_of;
use crate::carets::Carets;
use crate::carets::Shape;
use crate::carets::tab_width;
use crate::carets::with_text;
use crate::change::Change;
use crate::change::ChangeKind;
use crate::edit::Edit;
use crate::edit::apply;
use crate::edit::block::operate_on_block;
use crate::edit::block::selected_block;
use crate::edit::finish;
use crate::edit::registers::store;
use crate::edit::session::type_or_repeat;
use crate::edit::set_points;
use crate::engine::EditorCtx;
use crate::engine::finish_at;
use crate::engine::revision;
use crate::motion::Motion;
use crate::object::Object;
use crate::object::Span;
use crate::operator::Case;
use crate::operator::Operator;
use crate::operator::Target;
use crate::state::Caret;
use crate::state::Pending;
use crate::text::Text;
use crate::visual::size_of;

/// What an operator takes for one cursor, and where that leaves the cursor.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Taken {
    pub(crate) span: Span,
    pub(crate) cursor: usize,
    /// The column a cursor left on whole lines keeps, or `None` for their first word.
    pub(crate) column: Option<usize>,
    /// The spaces to keep in a register for a line that ends before the block taken.
    pub(crate) missing: usize,
}

/// The column a caret's cursor is drawn at, or the one its vertical motions keep.
pub(crate) fn column(text: Text, caret: &Caret, tab_width: usize) -> usize {
    caret.column.unwrap_or_else(|| column_of(text, caret.cursor, tab_width))
}

/// Where a cursor kept at `column`, if any, goes on `line`.
fn on_line(text: Text, line: usize, column: Option<usize>, tab_width: usize) -> usize {
    match column {
        Some(column) => text.on_char(char_at_column(text, line, column, tab_width)),
        None => text.first_non_blank(line),
    }
}

/// Applies `operator` to a visual selection.
pub(crate) fn operate_on_selection(
    editor: &mut Editor,
    ctx: &mut EditorCtx<'_>,
    operator: Operator,
    pending: Pending,
    carets: &Carets,
    shape: Shape,
) {
    let undo_to = revision(editor);
    let kind = ChangeKind::Operate { operator, target: size_of(editor, ctx, carets, shape) };
    let Pending { count, register, .. } = pending;
    let change = Change { kind, count, register, typed: None };
    if shape == Shape::Block {
        let block = selected_block(editor, ctx, carets);
        operate_on_block(editor, ctx, change, block, undo_to);
        return;
    }
    let taken = selected(editor, ctx, carets, shape);
    apply_operator(editor, ctx, change, taken, carets.primary, undo_to);
}

/// The text of each visual selection.
pub(crate) fn selected(
    editor: &Editor,
    ctx: &EditorCtx<'_>,
    carets: &Carets,
    shape: Shape,
) -> Vec<Taken> {
    let tab_width = tab_width(editor, ctx);
    with_text(editor, |text| {
        let taken = |caret: &Caret| {
            let (from, to) = (caret.from(), caret.to());
            let span = if shape == Shape::Lines {
                Span {
                    start: text.line_start(text.line_of(from)),
                    end: text.next_line_start(text.line_of(to)),
                    linewise: true,
                }
            } else {
                // The last line's end cannot be taken without the line.
                let last_end = text.line_end(text.last_line());
                Span { start: from, end: text.next(to).min(last_end.max(from)), linewise: false }
            };
            // Selecting lines upward leaves the cursor in its column.
            let is_upward = text.line_of(caret.cursor) < text.line_of(caret.anchor);
            let cursor = if shape == Shape::Lines && !is_upward { span.start } else { from };
            Taken { span, cursor, column: Some(column(text, caret, tab_width)), missing: 0 }
        };
        carets.all.iter().map(taken).collect()
    })
}

pub(crate) fn apply_operator(
    editor: &mut Editor,
    ctx: &mut EditorCtx<'_>,
    change: Change,
    mut taken: Vec<Taken>,
    primary: usize,
    undo_to: RevisionId,
) {
    let ChangeKind::Operate { operator, target } = change.kind else { return };
    // Cursors close together can take the same text, which goes once.
    taken.dedup_by(|next, kept| {
        let overlaps = next.span.start < kept.span.end;
        if overlaps {
            kept.span.end = kept.span.end.max(next.span.end);
        }
        overlaps
    });
    let cursors: Vec<usize> = taken.iter().map(|taken| taken.cursor).collect();
    let is_empty = takes_nothing(&taken, change.kind.is_blockwise());
    let blockwise = change.kind.is_blockwise();
    let has_text = with_text(editor, |text| text.len() > 0);

    match operator {
        Operator::Yank => {
            store(editor, ctx, change.register, &taken, None, blockwise);
            finish_at(editor, ctx, cursors, primary);
            return;
        }
        Operator::Delete => {
            if is_empty {
                finish_at(editor, ctx, cursors, primary);
                finish(editor, ctx, change, undo_to);
                return;
            }
            store(editor, ctx, change.register, &taken, Some(target), blockwise);
            delete(editor, ctx, &taken, primary);
        }
        Operator::Change => {
            // Taking nothing empties the register only when it is all there was to take.
            let took_all = matches!(
                target,
                Target::Motion(Motion::LineEnd | Motion::LastNonBlank)
                    | Target::Object { object: Object::Word { .. }, .. }
                    | Target::Selected { .. }
                    | Target::Block(_)
            );
            if has_text && (!is_empty || took_all) {
                store(editor, ctx, change.register, &taken, Some(target), blockwise);
            }
            clear(editor, ctx, &taken, primary);
            type_or_repeat(editor, ctx, change, undo_to, None);
            return;
        }
        Operator::Case(case) => {
            let spans: Vec<_> =
                taken.iter().map(|taken| (taken.span.start, taken.span.end)).collect();
            let cursors = recase(editor, ctx, &spans, case, &cursors);
            finish_at(editor, ctx, cursors, primary);
        }
        Operator::Replace(ch) => {
            let edits = with_text(editor, |text| {
                let edit = |taken: &Taken| {
                    let Span { start, end, .. } = taken.span;
                    let mut new = String::new();
                    let mut pos = start;
                    while pos < end {
                        let next = text.next(pos);
                        match text.char(pos) {
                            Some(_) => new.push(ch),
                            None => new.push_str(&text.string(pos, next)),
                        }
                        pos = next;
                    }
                    (start, end, Some(new.into()))
                };
                taken.iter().map(edit).collect()
            });
            let starts: Vec<_> = taken.iter().map(|taken| taken.span.start).collect();
            let cursors = apply(editor, ctx, edits, &starts, Assoc::Before);
            finish_at(editor, ctx, cursors, primary);
        }
        Operator::Indent | Operator::Unindent | Operator::Reindent | Operator::Comment(_) => {
            let levels = match target {
                Target::Selected { .. } | Target::Block(_) => change.count.unwrap_or(1),
                _ => 1,
            };
            on_lines(editor, ctx, operator, levels, &taken, primary);
        }
    }
    finish(editor, ctx, change, undo_to);
}

/// Whether there is nothing to put in a register. Lines of a block count even with no text.
pub(crate) fn takes_nothing(taken: &[Taken], blockwise: bool) -> bool {
    let has_lines = blockwise && taken.len() > 1;
    !has_lines && taken.iter().all(|taken| taken.span.start == taken.span.end)
}

/// Runs the editor's own edit of whole lines over `taken`.
fn on_lines(
    editor: &mut Editor,
    ctx: &mut EditorCtx<'_>,
    operator: Operator,
    levels: usize,
    taken: &[Taken],
    primary: usize,
) {
    let places: Vec<_> = with_text(editor, |text| {
        let place = |taken: &Taken| {
            let line = text.line_of(taken.cursor);
            (line, taken.cursor - text.line_start(line), taken.column)
        };
        taken.iter().map(place).collect()
    });
    let ranges = taken.iter().map(|taken| Range::new(taken.span.start, taken.span.end)).collect();
    editor.set_selection(Selection::new(ranges, primary.min(taken.len() - 1)));

    let levels = levels.min(u16::MAX.into()) as u16;
    let config = ctx.config();
    match operator {
        Operator::Indent => {
            editor.indent(levels, &config.editor, ctx.runtime());
        }
        Operator::Unindent => {
            editor.unindent(levels, &config.editor, ctx.runtime());
        }
        Operator::Comment(style) => {
            if let Err(error) = editor.toggle_comments(style, &config.editor, ctx.runtime()) {
                let notice = Notification::info(error.to_string());
                ctx.dispatch().dispatch_event::<UserNotification>(notice);
            }
        }
        _ => {
            editor.reindent_selection(&config.editor, ctx.runtime());
        }
    }
    let tab_width = tab_width(editor, ctx);
    let cursors: Vec<_> = with_text(editor, |text| {
        let cursor = |&(line, column, kept): &(usize, usize, Option<usize>)| match operator {
            Operator::Comment(_) => (text.line_start(line) + column).min(text.line_end(line)),
            _ => on_line(text, line, kept, tab_width),
        };
        places.iter().map(cursor).collect()
    });
    finish_at(editor, ctx, cursors, primary);
}

fn delete(editor: &mut Editor, ctx: &mut EditorCtx<'_>, taken: &[Taken], primary: usize) {
    let edits: Vec<Edit> = with_text(editor, |text| {
        let edit = |taken: &Taken| {
            let Span { mut start, end, linewise } = taken.span;
            // The last line has no terminator to take, so the one before it goes.
            if linewise && end == text.len() && text.is_line_end(end) && start > 0 {
                let unterminated = text.line_end(text.last_line()) == text.len();
                if unterminated {
                    start = text.line_end(text.line_of(start) - 1);
                }
            }
            (start, end, None)
        };
        taken.iter().map(edit).collect()
    });
    let starts: Vec<_> = edits.iter().map(|(start, ..)| *start).collect();
    let landed = apply(editor, ctx, edits, &starts, Assoc::Before);
    let tab_width = tab_width(editor, ctx);
    let cursors: Vec<_> = with_text(editor, |text| {
        let cursor = |(pos, taken): (&usize, &Taken)| {
            if taken.span.linewise {
                on_line(text, text.line_of(*pos), taken.column, tab_width)
            } else {
                *pos
            }
        };
        landed.iter().zip(taken).map(cursor).collect()
    });
    finish_at(editor, ctx, cursors, primary);
}

/// Deletes what `c` takes, leaving the first line's indentation when that is whole lines, with
/// cursors where typing goes.
pub(crate) fn clear(editor: &mut Editor, ctx: &mut EditorCtx<'_>, taken: &[Taken], primary: usize) {
    let edits: Vec<Edit> = with_text(editor, |text| {
        let edit = |taken: &Taken| {
            let Span { start, end, linewise } = taken.span;
            if !linewise {
                return (start, end, None);
            }
            let last = text.line_of(text.prev(end).max(start));
            (text.indent_end(text.line_of(start)), text.line_end(last), None)
        };
        taken.iter().map(edit).collect()
    });
    let starts: Vec<_> = edits.iter().map(|(start, ..)| *start).collect();
    let cursors = apply(editor, ctx, edits, &starts, Assoc::Before);
    set_points(editor, cursors, primary);
}

pub(crate) fn recase(
    editor: &mut Editor,
    ctx: &EditorCtx<'_>,
    spans: &[(usize, usize)],
    case: Case,
    keep: &[usize],
) -> Vec<usize> {
    let changed = |ch: char| -> String {
        match case {
            Case::Lower => ch.to_lowercase().collect(),
            Case::Upper => ch.to_uppercase().collect(),
            Case::Toggle if ch.is_uppercase() => ch.to_lowercase().collect(),
            Case::Toggle => ch.to_uppercase().collect(),
        }
    };
    let edits = with_text(editor, |text| {
        let edit = |&(start, end): &(usize, usize)| {
            let after: String = text.slice().slice(start..end).chars().map(changed).collect();
            (start, end, Some(after.into()))
        };
        spans.iter().map(edit).collect::<Vec<Edit>>()
    });
    let starts: Vec<_> = spans.iter().map(|(start, _)| *start).collect();
    let landed = apply(editor, ctx, edits, &starts, Assoc::Before);
    // Lengths hold but for a few letters, so an offset into the text stays put.
    let kept = keep.iter().zip(&starts).zip(landed);
    kept.map(|((keep, start), landed)| landed + (keep - start.min(keep))).collect()
}
