//! Entering, leaving and reshaping visual selections.

use keydo_core::tui::widget::editor::Editor;

use crate::block::Block;
use crate::block::char_at_column;
use crate::carets::Carets;
use crate::carets::Shape;
use crate::carets::carets;
use crate::carets::set_carets;
use crate::carets::tab_width;
use crate::carets::with_text;
use crate::edit::block::selected_block;
use crate::engine::EditorCtx;
use crate::engine::cancel;
use crate::engine::finish_at;
use crate::engine::take_pending;
use crate::motion::Motion;
use crate::motion::Purpose;
use crate::operator::Target;
use crate::state::Caret;
use crate::state::LINE_ENDS;
use crate::state::LastCaret;
use crate::state::LastVisual;
use crate::state::window;
use crate::text::Text;

/// Goes to a visual mode, or leaves it when already there.
pub(crate) fn visual(editor: &mut Editor, ctx: &mut EditorCtx<'_>, shape: Shape) {
    let now = Shape::of(ctx.mode());
    if now == shape {
        exit_visual(editor, ctx);
        return;
    }
    let pending = take_pending(ctx);
    let mut carets = carets(editor, ctx);
    if now == Shape::Cursor {
        for caret in &mut carets.all {
            *caret = Caret { column: caret.column, ..Caret::at(caret.cursor) };
            if let (Shape::Chars | Shape::Block, Some(count)) = (shape, pending.count) {
                let motion = Motion::Right;
                let right =
                    |text: Text| motion.landing(text, caret.cursor, Some(count - 1), Purpose::Move);
                if let Some(landing) = with_text(editor, right).filter(|_| count > 1) {
                    caret.cursor = landing.pos;
                }
            }
        }
    }
    window(ctx, |state| state.pending.register = pending.register);
    set_carets(editor, ctx, carets, shape);
    shape.enter(ctx);
}

/// Leaves visual mode with the cursors where they are.
pub(crate) fn exit_visual(editor: &mut Editor, ctx: &mut EditorCtx<'_>) {
    cancel(ctx);
    let carets = carets(editor, ctx);
    remember_visual(editor, ctx);
    finish_at(editor, ctx, carets.all.iter().map(|caret| caret.cursor), carets.primary);
}

/// Remembers the visual selection for `gv`, and gives its carets.
pub(crate) fn remember_visual(editor: &Editor, ctx: &mut EditorCtx<'_>) -> Carets {
    let carets = carets(editor, ctx);
    let places = with_text(editor, |text| {
        let place = |caret: &Caret| LastCaret {
            anchor: text.place(caret.anchor),
            cursor: text.place(caret.cursor),
            column: caret.column,
        };
        carets.all.iter().map(place).collect()
    });
    let buffer = editor.document().buffer().read().id();
    let shape = Shape::of(ctx.mode());
    let last = LastVisual { buffer, carets: places, primary: carets.primary, shape };
    window(ctx, |state| state.last_visual = Some(last));
    carets
}

/// The size of a visual selection, for `.` to use again.
pub(crate) fn size_of(
    editor: &Editor,
    ctx: &EditorCtx<'_>,
    carets: &Carets,
    shape: Shape,
) -> Target {
    let caret = carets.all[carets.primary];
    if shape == Shape::Block {
        return Target::Block(selected_block(editor, ctx, carets).size());
    }
    with_text(editor, |text| {
        let (first, last) = (text.line_of(caret.from()), text.line_of(caret.to()));
        let mut pos = if first == last { caret.from() } else { text.line_start(last) };
        let mut chars = 1;
        while pos < caret.to() {
            pos = text.next(pos);
            chars += 1;
        }
        if caret.column == Some(LINE_ENDS) {
            chars = usize::MAX;
        }
        Target::Selected { lines: last - first + 1, chars, linewise: shape == Shape::Lines }
    })
}

/// Selects what visual mode last did.
pub(crate) fn reselect(editor: &mut Editor, ctx: &mut EditorCtx<'_>) {
    cancel(ctx);
    let buffer = editor.document().buffer().read().id();
    let last = window(ctx, |state| state.last_visual.clone());
    let Some(last) = last.filter(|last| last.buffer == buffer) else { return };
    let all = with_text(editor, |text| {
        let clamp = |caret: &LastCaret| Caret {
            anchor: text.at(caret.anchor),
            cursor: text.at(caret.cursor),
            column: caret.column,
        };
        last.carets.iter().map(clamp).collect()
    });
    set_carets(editor, ctx, Carets { all, primary: last.primary }, last.shape);
    last.shape.enter(ctx);
}

/// Swaps which end of each visual selection moves.
pub(crate) fn swap_ends(editor: &mut Editor, ctx: &mut EditorCtx<'_>) {
    let mut carets = carets(editor, ctx);
    for caret in &mut carets.all {
        *caret = Caret { anchor: caret.cursor, cursor: caret.anchor, column: None };
    }
    set_carets(editor, ctx, carets, Shape::of(ctx.mode()));
}

/// Moves the other side of a block, the cursor staying on its line. Other selections have one
/// other end.
pub(crate) fn swap_sides(editor: &mut Editor, ctx: &mut EditorCtx<'_>) {
    if Shape::of(ctx.mode()) != Shape::Block {
        swap_ends(editor, ctx);
        return;
    }
    let tab_width = tab_width(editor, ctx);
    let mut carets = carets(editor, ctx);
    with_text(editor, |text| {
        for caret in &mut carets.all {
            let block = Block::of(text, Caret { column: None, ..*caret }, tab_width);
            let right = block.right.map_or(block.left, |right| right - 1);
            let on = |pos, column| char_at_column(text, text.line_of(pos), column, tab_width);
            let (mut anchor, mut cursor) = (on(caret.anchor, block.left), on(caret.cursor, right));
            if cursor == caret.cursor {
                (anchor, cursor) = (on(caret.anchor, right), on(caret.cursor, block.left));
            }
            *caret = Caret { anchor, cursor, column: None };
        }
    });
    set_carets(editor, ctx, carets, Shape::Block);
}
