//! Vim's cursors and selections, and how the editor's selection shows them.

use keydo_buffer_search::LastSearch;
use keydo_core::mode::ModeId;
use keydo_core::position::Position;
use keydo_core::selection::Range;
use keydo_core::selection::Selection;
use keydo_core::tui::widget::editor::Editor;

use crate::EditorNormal;
use crate::EditorVisual;
use crate::EditorVisualBlock;
use crate::EditorVisualLine;
use crate::block::Block;
use crate::block::column_of;
use crate::engine::EditorCtx;
use crate::engine::set_mode;
use crate::operator::Target;
use crate::state::Caret;
use crate::state::ShownSelection;
use crate::state::window;
use crate::text::Text;

/// How the editor's selection shows its carets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Shape {
    Cursor,
    Chars,
    Lines,
    Block,
}

impl Shape {
    /// What an operator takes of a visual selection.
    pub(crate) fn target(self) -> Target {
        if self == Self::Block { Target::Block } else { Target::Selected }
    }

    pub(crate) fn of(mode: ModeId) -> Self {
        if mode == ModeId::of::<EditorVisual>() {
            Self::Chars
        } else if mode == ModeId::of::<EditorVisualLine>() {
            Self::Lines
        } else if mode == ModeId::of::<EditorVisualBlock>() {
            Self::Block
        } else {
            Self::Cursor
        }
    }

    /// Goes to the visual mode that selects this shape.
    pub(crate) fn enter(self, ctx: &mut EditorCtx<'_>) {
        match self {
            Self::Cursor => set_mode::<EditorNormal>(ctx),
            Self::Chars => set_mode::<EditorVisual>(ctx),
            Self::Lines => set_mode::<EditorVisualLine>(ctx),
            Self::Block => set_mode::<EditorVisualBlock>(ctx),
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct Carets {
    pub(crate) all: Vec<Caret>,
    pub(crate) primary: usize,
}

pub(crate) fn with_text<R>(editor: &Editor, f: impl FnOnce(Text) -> R) -> R {
    let buffer = editor.document().buffer().read();
    f(Text::new(buffer.rope().slice(..))
        .searched_for(LastSearch::of(&buffer))
        .parsed_as(buffer.syntax()))
}

pub(crate) fn tab_width(editor: &Editor, ctx: &EditorCtx<'_>) -> usize {
    let buffer = editor.document().buffer().read();
    usize::from(buffer.indentation(&ctx.config().editor).tab_width().get())
}

pub(crate) fn carets(editor: &Editor, ctx: &mut EditorCtx<'_>) -> Carets {
    let selection = editor.document().selection();
    let primary = selection.primary_index();
    let shape = Shape::of(ctx.mode());
    if matches!(shape, Shape::Lines | Shape::Block) {
        let kept = window(ctx, |state| {
            let shown = state.shown.as_ref().filter(|it| it.shown == *selection)?;
            Some(Carets { all: shown.carets.clone(), primary: shown.primary })
        });
        if let Some(kept) = kept {
            return kept;
        }
    }
    let all = with_text(editor, |text| {
        let caret = |range: &Range| {
            let column = range.old_visual_position.map(|position| position.col);
            if shape == Shape::Cursor {
                return Caret { column, ..Caret::at(range.from()) };
            }
            let anchor =
                if range.anchor > range.head { text.prev(range.anchor) } else { range.anchor };
            Caret { anchor, cursor: range.cursor(text.slice()), column }
        };
        selection.iter().map(caret).collect::<Vec<_>>()
    });
    if shape == Shape::Block {
        // Something else selected this, so the block is what its primary range spans.
        return Carets { all: vec![all[primary]], primary: 0 };
    }
    Carets { all, primary }
}

pub(crate) fn set_carets(
    editor: &mut Editor,
    ctx: &mut EditorCtx<'_>,
    carets: Carets,
    shape: Shape,
) {
    let Carets { all, primary } = carets;
    let selection = if shape == Shape::Block {
        show_block(editor, ctx, all[primary])
    } else {
        with_text(editor, |text| {
            let ranges = all.iter().map(|caret| {
                let (from, to) = (caret.from(), caret.to());
                let (start, end) = match shape {
                    Shape::Cursor => (caret.cursor, caret.cursor),
                    Shape::Lines => {
                        let (first, last) = (text.line_of(from), text.line_of(to));
                        (text.line_start(first), text.next_line_start(last))
                    }
                    _ => (from, text.next(to)),
                };
                let backward = shape != Shape::Cursor && caret.cursor < caret.anchor;
                let mut range =
                    if backward { Range::new(end, start) } else { Range::new(start, end) };
                range.old_visual_position = caret.column.map(|col| Position { row: 0, col });
                range
            });
            Selection::new(ranges.collect(), primary)
        })
    };
    let shown = match shape {
        // Merged ranges no longer pair with their carets, which are then read from the lines.
        Shape::Lines => (selection.len() == all.len()).then_some((all, primary)),
        Shape::Block => Some((vec![all[primary]], 0)),
        _ => None,
    };
    if let Some((carets, primary)) = shown {
        let shown = ShownSelection { shown: selection.clone(), carets, primary };
        window(ctx, |state| state.shown = Some(shown));
    }
    editor.set_selection(selection);
}

/// A range for each line of the block a caret spans, the primary one on its cursor's.
fn show_block(editor: &Editor, ctx: &EditorCtx<'_>, caret: Caret) -> Selection {
    let tab_width = tab_width(editor, ctx);
    with_text(editor, |text| {
        let block = Block::of(text, caret, tab_width);
        let cursor_line = text.line_of(caret.cursor);
        let column = |pos| column_of(text, pos, tab_width);
        let backward = column(caret.cursor) < column(caret.anchor);
        let mut primary = 0;
        let mut ranges = Vec::new();
        for line in block.first..=block.last {
            let on_line = block.on_line(text, line).filter(|(start, end)| start < end);
            let (start, end) = match on_line {
                Some(on_line) => on_line,
                // The cursor shows even where the block has nothing.
                None if line == cursor_line => (caret.cursor, text.next(caret.cursor)),
                None => continue,
            };
            if line == cursor_line {
                primary = ranges.len();
            }
            ranges.push(if backward { Range::new(end, start) } else { Range::new(start, end) });
        }
        Selection::new(ranges.into(), primary)
    })
}
