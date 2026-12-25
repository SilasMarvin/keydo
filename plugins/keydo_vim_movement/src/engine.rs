//! Runs commands on the editor: reads its cursors, asks the motions and operators what to do, and
//! applies it.

use keydo_core::context::CtxMut;
use keydo_core::context::Of;
use keydo_core::history::RevisionId;
use keydo_core::mode::Mode;
use keydo_core::mode::ModeId;
use keydo_core::movement::Direction;
use keydo_core::movement::Movement;
use keydo_core::plugin::deps::ratatui::layout::Rect;
use keydo_core::position::Position;
use keydo_core::selection::Range;
use keydo_core::tui::widget::editor::Editor;
use keydo_jump_list::Location;

use crate::EditorNormal;
use crate::EditorOperatorPending;
use crate::EditorVisual;
use crate::EditorVisualLine;
use crate::carets::Carets;
use crate::carets::Shape;
use crate::carets::carets;
use crate::carets::set_carets;
use crate::carets::with_text;
use crate::change::Change;
use crate::change::ChangeKind;
use crate::edit;
use crate::edit::block::collapse;
use crate::edit::operate::operate_on_selection;
use crate::motion::Find;
use crate::motion::Motion;
use crate::motion::Purpose;
use crate::motion::reversed;
use crate::object::Object;
use crate::operator::Operator;
use crate::operator::Target;
use crate::state::Caret;
use crate::state::LINE_ENDS;
use crate::state::Pending;
use crate::state::shared;
use crate::state::window;
use crate::visual::remember_visual;

pub(crate) type EditorCtx<'a> = CtxMut<'a, Of<Editor>>;

pub(crate) fn set_mode<M: Mode<Widget = Editor>>(ctx: &mut EditorCtx<'_>) {
    let editor = ctx.handle();
    ctx.set_mode::<M>(editor);
}

pub(crate) fn revision(editor: &Editor) -> RevisionId {
    editor.document().buffer().read().history().current_revision()
}

/// The count typed before the key now running, if any.
pub(crate) fn typed_count(ctx: &EditorCtx<'_>) -> Option<usize> {
    ctx.pending_keys().count.map(|count| count.get())
}

/// The command so far, its count multiplied by the one typed before this key.
pub(crate) fn take_pending(ctx: &mut EditorCtx<'_>) -> Pending {
    let typed = typed_count(ctx);
    let pending = window(ctx, |state| std::mem::take(&mut state.pending));
    let count = match (pending.count, typed) {
        (Some(before), Some(typed)) => Some(before.saturating_mul(typed).min(u16::MAX.into())),
        (before, typed) => before.or(typed),
    };
    Pending { count, ..pending }
}

/// Puts a cursor at each position and goes to normal mode.
pub(crate) fn finish_at(
    editor: &mut Editor,
    ctx: &mut EditorCtx<'_>,
    cursors: impl IntoIterator<Item = usize>,
    primary: usize,
) {
    let all: Vec<_> = with_text(editor, |text| {
        cursors.into_iter().map(|pos| Caret::at(text.on_char(pos))).collect()
    });
    if !all.is_empty() {
        let primary = primary.min(all.len() - 1);
        set_carets(editor, ctx, Carets { all, primary }, Shape::Cursor);
    }
    set_mode::<EditorNormal>(ctx);
}

/// Moves, extends or operates, as the mode has it.
pub(crate) fn motion(editor: &mut Editor, ctx: &mut EditorCtx<'_>, motion: Motion) {
    let pending = take_pending(ctx);
    leave_operator_pending(ctx);
    if let Some(operator) = pending.operator {
        operate(editor, ctx, operator, Target::Motion(motion), pending);
        return;
    }

    let shape = Shape::of(ctx.mode());
    let carets = carets(editor, ctx);
    travel(editor, ctx, carets, motion, pending.count, shape);
}

/// Moves `carets`, which are of `shape`.
pub(crate) fn travel(
    editor: &mut Editor,
    ctx: &mut EditorCtx<'_>,
    mut carets: Carets,
    motion: Motion,
    count: Option<usize>,
    shape: Shape,
) {
    let from = Location::of(editor);
    for caret in &mut carets.all {
        if let Some((cursor, column)) = moved(editor, ctx, *caret, motion, count, shape) {
            let anchor = if shape == Shape::Cursor { cursor } else { caret.anchor };
            *caret = Caret { anchor, cursor, column };
        }
    }
    set_carets(editor, ctx, carets, shape);
    if motion.is_jump() && !Location::of(editor).same_place(&from, ctx.buffers()) {
        keydo_jump_list::push(&mut ctx.in_window_mut(), from);
    }
}

/// Where `motion` takes a caret's cursor, and the column it then keeps.
fn moved(
    editor: &mut Editor,
    ctx: &mut EditorCtx<'_>,
    caret: Caret,
    motion: Motion,
    count: Option<usize>,
    shape: Shape,
) -> Option<(usize, Option<usize>)> {
    let on_char = |editor: &Editor, pos| {
        if shape == Shape::Cursor { with_text(editor, |text| text.on_char(pos)) } else { pos }
    };
    if let Motion::Rows(direction) = motion {
        let (pos, column) = vertical(editor, ctx, caret, direction, count.unwrap_or(1), true);
        return Some((on_char(editor, pos), column));
    }
    let lines = with_text(editor, |text| {
        motion.target_line(text, caret.cursor, count).map(|to| (text.line_of(caret.cursor), to))
    });
    if let Some((line, to)) = lines {
        let direction = if to < line { Direction::Backward } else { Direction::Forward };
        let (pos, column) = vertical(editor, ctx, caret, direction, line.abs_diff(to), false);
        return Some((on_char(editor, pos), column));
    }
    let purpose = if shape == Shape::Cursor { Purpose::Move } else { Purpose::Select };
    let landing = with_text(editor, |text| motion.landing(text, caret.cursor, count, purpose));
    let column = match motion {
        Motion::LineEnd => Some(LINE_ENDS),
        Motion::Column => Some(count.unwrap_or(1) - 1),
        _ => None,
    };
    let Some(landing) = landing else {
        // `2$` on the last line keeps to line ends without moving.
        return (motion == Motion::LineEnd).then_some((caret.cursor, column));
    };
    Some((on_char(editor, landing.pos), column))
}

/// Moves a caret's cursor over lines, or over drawn rows, keeping its column. The editor does it,
/// as columns depend on how text is drawn.
pub(crate) fn vertical(
    editor: &mut Editor,
    ctx: &mut EditorCtx<'_>,
    caret: Caret,
    direction: Direction,
    mut lines: usize,
    rows: bool,
) -> (usize, Option<usize>) {
    if caret.column == Some(LINE_ENDS) && !rows {
        let pos = with_text(editor, |text| {
            let line = text.line_of(caret.cursor);
            text.line_end(match direction {
                Direction::Forward => line + lines,
                Direction::Backward => line - lines,
            })
        });
        return (pos, caret.column);
    }
    let Some(area) = ctx.area() else { return (caret.cursor, caret.column) };

    let shown = editor.document().selection().clone();
    let mut range = Range::point(caret.cursor);
    range.old_visual_position = caret.column.map(|col| Position { row: 0, col });
    editor.set_selection(range.into());
    let mode = Some(ctx.mode());
    while lines > 0 {
        let step = lines.min(u16::MAX.into()) as u16;
        lines -= usize::from(step);
        let (stay, window) = (Movement::Move, ctx.in_window());
        match (direction, rows) {
            (Direction::Forward, false) => editor.move_line_down(step, stay, area, mode, window),
            (Direction::Backward, false) => editor.move_line_up(step, stay, area, mode, window),
            (Direction::Forward, true) => {
                editor.move_visual_line_down(step, stay, area, mode, window);
            }
            (Direction::Backward, true) => {
                editor.move_visual_line_up(step, stay, area, mode, window);
            }
        }
    }
    // The editor goes on to the empty line a rope has after a final newline.
    let is_past_end = |editor: &Editor| {
        let head = editor.document().selection().primary().from();
        with_text(editor, |text| text.slice().char_to_line(head) > text.last_line())
    };
    if rows && direction == Direction::Forward && is_past_end(editor) {
        editor.move_visual_line_up(1, Movement::Move, area, mode, ctx.in_window());
    }
    let landed = editor.document().selection().primary();
    editor.set_selection(shown);
    (landed.from(), landed.old_visual_position.map(|position| position.col))
}

/// Runs an editor movement that depends on the view, then puts the primary caret where it left
/// the cursor.
pub(crate) fn in_view(
    editor: &mut Editor,
    ctx: &mut EditorCtx<'_>,
    go: impl FnOnce(&mut Editor, &mut EditorCtx<'_>, Rect, ModeId),
) {
    let Some(area) = ctx.area() else { return };
    let mode = ctx.mode();
    let shape = Shape::of(mode);
    let carets = carets(editor, ctx);
    let caret = carets.all[carets.primary];
    let mut range = Range::point(caret.cursor);
    range.old_visual_position =
        caret.column.filter(|col| *col != LINE_ENDS).map(|col| Position { row: 0, col });
    editor.set_selection(range.into());
    go(editor, ctx, area, mode);
    let landed = editor.document().selection().primary();
    let cursor = with_text(editor, |text| text.on_char(landed.from()));
    let anchor = if shape == Shape::Cursor { cursor } else { caret.anchor };
    let column = landed.old_visual_position.map(|position| position.col);
    let all = vec![Caret { anchor, cursor, column }];
    set_carets(editor, ctx, Carets { all, primary: 0 }, shape);
}

/// Takes the command so far, for an action that waits for one more key to hold and [`resume`]. A
/// key it cannot use, such as `Esc`, then drops the whole command.
pub(crate) fn hold(ctx: &mut EditorCtx<'_>) -> Pending {
    let pending = window(ctx, |state| std::mem::take(&mut state.pending));
    leave_operator_pending(ctx);
    pending
}

pub(crate) fn resume(ctx: &mut EditorCtx<'_>, held: Pending) {
    window(ctx, |state| state.pending = held);
}

fn leave_operator_pending(ctx: &mut EditorCtx<'_>) {
    if ctx.mode() == ModeId::of::<EditorOperatorPending>() {
        set_mode::<EditorNormal>(ctx);
    }
}

pub(crate) fn find(editor: &mut Editor, ctx: &mut EditorCtx<'_>, find: Find) {
    shared(ctx, |state| state.last_find = Some(find));
    motion(editor, ctx, Motion::Find { find, again: false });
}

pub(crate) fn repeat_find(editor: &mut Editor, ctx: &mut EditorCtx<'_>, backwards: bool) {
    let Some(mut find) = shared(ctx, |state| state.last_find) else {
        cancel(ctx);
        return;
    };
    if backwards {
        find.direction = reversed(find.direction);
    }
    motion(editor, ctx, Motion::Find { find, again: true });
}

/// Drops the command being typed.
pub(crate) fn cancel(ctx: &mut EditorCtx<'_>) {
    window(ctx, |state| state.pending = Pending::default());
    leave_operator_pending(ctx);
}

/// `Esc` outside insert and visual mode: drops the command being typed or, when there is none,
/// every cursor but the primary.
pub(crate) fn escape(editor: &mut Editor, ctx: &mut EditorCtx<'_>) {
    let has_command = ctx.mode() != ModeId::of::<EditorNormal>()
        || typed_count(ctx).is_some()
        || window(ctx, |state| state.pending != Pending::default());
    cancel(ctx);
    if !has_command {
        let primary = editor.document().selection().primary();
        editor.set_selection(primary.into());
    }
}

/// An operator's key: waits for its target in normal mode, takes lines when doubled, and applies
/// to a visual selection at once.
pub(crate) fn operator(editor: &mut Editor, ctx: &mut EditorCtx<'_>, operator: Operator) {
    let pending = take_pending(ctx);
    match Shape::of(ctx.mode()) {
        Shape::Cursor if ctx.mode() == ModeId::of::<EditorOperatorPending>() => {
            set_mode::<EditorNormal>(ctx);
            // `gcc` ends in the key that is `c` by itself.
            let is_doubled = match pending.operator {
                Some(Operator::Comment(_)) => {
                    matches!(operator, Operator::Comment(_) | Operator::Change)
                }
                waiting => waiting == Some(operator),
            };
            if let Some(waiting) = pending.operator.filter(|_| is_doubled) {
                operate(editor, ctx, waiting, Target::Lines, pending);
            }
        }
        Shape::Cursor => {
            let operator = Some(operator);
            window(ctx, |state| state.pending = Pending { operator, ..pending });
            set_mode::<EditorOperatorPending>(ctx);
        }
        shape => {
            let carets = remember_visual(editor, ctx);
            operate_on_selection(editor, ctx, operator, pending, &carets, shape);
        }
    }
}

/// What an uppercase operator takes of a block. Of other selections it takes whole lines.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OfBlock {
    Block,
    ToLineEnds,
    Lines,
}

/// Applies an uppercase operator to a visual selection.
pub(crate) fn operator_on_lines(
    editor: &mut Editor,
    ctx: &mut EditorCtx<'_>,
    operator: Operator,
    of_block: OfBlock,
) {
    let pending = take_pending(ctx);
    let mut shape = Shape::of(ctx.mode());
    let mut carets = remember_visual(editor, ctx);
    if shape == Shape::Block && of_block == OfBlock::Lines {
        // So that undoing it leaves one cursor.
        collapse(editor, None);
    }
    if shape != Shape::Block || of_block == OfBlock::Lines {
        shape = Shape::Lines;
    } else if of_block == OfBlock::ToLineEnds {
        carets.all[carets.primary].column = Some(LINE_ENDS);
    }
    operate_on_selection(editor, ctx, operator, pending, &carets, shape);
}

/// Applies `operator` to `target` with nothing left to type.
pub(crate) fn operate(
    editor: &mut Editor,
    ctx: &mut EditorCtx<'_>,
    operator: Operator,
    target: Target,
    pending: Pending,
) {
    let Pending { count, register, .. } = pending;
    let kind = ChangeKind::Operate { operator, target };
    edit::make(editor, ctx, Change { kind, count, register, typed: None });
}

/// Where an operator that leaves the cursor at the start of what it took puts it.
pub(crate) fn operated_from(
    editor: &mut Editor,
    ctx: &mut EditorCtx<'_>,
    caret: Caret,
    operator: Operator,
    target: Target,
    count: Option<usize>,
    start: usize,
) -> usize {
    let from = caret.cursor;
    let Target::Motion(motion) = target else {
        return match target {
            Target::Object { .. } => start,
            Target::Lines if operator != Operator::Yank && count.is_none_or(|count| count == 1) => {
                with_text(editor, |text| from.min(text.first_non_blank(text.line_of(from))))
            }
            _ => from,
        };
    };
    let lines = with_text(editor, |text| {
        motion.target_line(text, from, count).map(|to| (text.line_of(from), to))
    });
    match lines {
        Some((line, to)) if to < line => {
            let (pos, _) = vertical(editor, ctx, caret, Direction::Backward, line - to, false);
            with_text(editor, |text| text.on_char(pos))
        }
        Some(_) => from,
        None => {
            let landing =
                with_text(editor, |text| motion.landing(text, from, count, Purpose::Operate));
            match landing {
                // Like `yy`, `y_` leaves the cursor alone.
                Some(_) if motion == Motion::CurrentLine && operator == Operator::Yank => from,
                Some(landing) => landing.pos.min(from),
                None => start,
            }
        }
    }
}

pub(crate) fn object(editor: &mut Editor, ctx: &mut EditorCtx<'_>, object: Object, around: bool) {
    let pending = take_pending(ctx);
    leave_operator_pending(ctx);
    if let Some(operator) = pending.operator {
        operate(editor, ctx, operator, Target::Object { object, around }, pending);
        return;
    }

    let mut shape = Shape::of(ctx.mode());
    let mut carets = carets(editor, ctx);
    let count = pending.count.unwrap_or(1);
    let (mut found, mut linewise) = (false, false);
    with_text(editor, |text| {
        for caret in &mut carets.all {
            let grown = object.grown(text, *caret, count, around, shape == Shape::Lines);
            if let Some((grown, is_of_lines)) = grown {
                *caret = grown;
                found = true;
                linewise |= is_of_lines;
            }
        }
    });
    if !found {
        return;
    }
    if linewise {
        shape = Shape::Lines;
        set_mode::<EditorVisualLine>(ctx);
    } else if shape == Shape::Lines {
        shape = Shape::Chars;
        set_mode::<EditorVisual>(ctx);
    }
    set_carets(editor, ctx, carets, shape);
}

pub(crate) fn name_register(ctx: &mut EditorCtx<'_>, name: char) {
    let typed = typed_count(ctx);
    window(ctx, |state| {
        state.pending.register = Some(name);
        state.pending.count = state.pending.count.or(typed);
    });
}
