//! Searching as a motion, with the prompt and last search of `keydo_buffer_search`.

use keydo_buffer_search::LastSearch;
use keydo_buffer_search::SearchCommand;
use keydo_buffer_search::open_for;
use keydo_core::action::invocation::ActionInvocation;
use keydo_core::movement::Direction;
use keydo_core::selection::Range;
use keydo_core::selection::Selection;
use keydo_core::tui::widget::editor::Editor;

use crate::actions::DropSearch;
use crate::actions::GotoSearchedMatch;
use crate::carets::Carets;
use crate::carets::Shape;
use crate::carets::carets;
use crate::carets::with_text;
use crate::edit::block::selected_block;
use crate::edit::block::taken;
use crate::edit::operate::Taken;
use crate::edit::operate::selected;
use crate::engine::EditorCtx;
use crate::engine::cancel;
use crate::engine::motion;
use crate::engine::set_mode;
use crate::engine::take_pending;
use crate::engine::travel;
use crate::motion::Motion;
use crate::object::Span;
use crate::state::Caret;
use crate::state::window;
use crate::text::Class;
use crate::visual::remember_visual;

/// Opens the prompt. What is typed before it, such as an operator, waits for the match.
pub(crate) fn prompt(editor: &Editor, ctx: &mut EditorCtx<'_>, direction: Direction) {
    let pending = take_pending(ctx);
    window(ctx, |state| state.pending = pending);
    let preview = match Shape::of(ctx.mode()) {
        Shape::Cursor => {
            |_: &Selection, found: std::ops::Range<usize>| Selection::single(found.start, found.end)
        }
        _ => |shown: &Selection, found: std::ops::Range<usize>| {
            let shown = shown.primary();
            let anchor = if shown.anchor > found.start { shown.to() } else { shown.from() };
            Range::new(anchor, found.start).into()
        },
    };
    let command = SearchCommand {
        direction,
        count: pending.count.unwrap_or(1),
        preview,
        then: ActionInvocation::of::<GotoSearchedMatch>(()),
        cancelled: ActionInvocation::of::<DropSearch>(()),
    };
    open_for(editor, ctx, command);
}

/// Finishes the command the prompt was opened for, once it has the pattern.
pub(crate) fn go_to_match(editor: &mut Editor, ctx: &mut EditorCtx<'_>) {
    motion(editor, ctx, Motion::Search { reversed: false, from_word: false });
}

/// Searches for the word under the cursor, or for a visual selection's text. Only `whole` words
/// match a word's.
pub(crate) fn search_here(
    editor: &mut Editor,
    ctx: &mut EditorCtx<'_>,
    direction: Direction,
    whole: bool,
) {
    let shape = Shape::of(ctx.mode());
    let carets = carets(editor, ctx);
    let caret = carets.all[carets.primary];
    let selected = (shape != Shape::Cursor).then(|| selected_text(editor, ctx, &carets, shape));
    let pattern = with_text(editor, |text| {
        if let Some(selected) = selected {
            return Some(regex::escape(&selected));
        }
        let (start, end) = text.word_at(caret.cursor)?;
        let word = regex::escape(&text.string(start, end));
        let bounded = whole && text.class(start, false) == Class::Word;
        Some(if bounded { format!(r"\b{word}\b") } else { word })
    });
    // Unlike what is typed at the prompt, it matches in its own case only.
    let search = pattern
        .filter(|pattern| !pattern.is_empty())
        .and_then(|pattern| LastSearch::new(&format!("(?-i:{pattern})"), direction));
    let Some(search) = search else {
        cancel(ctx);
        return;
    };
    search.remember(&mut editor.document().buffer().write());
    if shape == Shape::Cursor {
        motion(editor, ctx, Motion::Search { reversed: false, from_word: true });
        return;
    }

    let pending = take_pending(ctx);
    remember_visual(editor, ctx);
    let from = match direction {
        Direction::Forward => caret.cursor,
        Direction::Backward => caret.from(),
    };
    let from = Carets { all: vec![Caret::at(from)], primary: 0 };
    let next = Motion::Search { reversed: false, from_word: false };
    travel(editor, ctx, from, next, pending.count, Shape::Cursor);
    set_mode::<crate::EditorNormal>(ctx);
}

/// What the primary cursor selects, less the end of its last line.
fn selected_text(editor: &Editor, ctx: &EditorCtx<'_>, carets: &Carets, shape: Shape) -> String {
    let string = |taken: &Taken| {
        let Span { start, end, .. } = taken.span;
        with_text(editor, |text| text.string(start, end))
    };
    if shape == Shape::Block {
        let block = selected_block(editor, ctx, carets);
        let lines: Vec<_> = taken(editor, ctx, block).iter().map(string).collect();
        return lines.join("\n");
    }
    let taken = selected(editor, ctx, carets, shape);
    let text = string(&taken[carets.primary]);
    text.trim_end_matches(['\r', '\n']).to_owned()
}
