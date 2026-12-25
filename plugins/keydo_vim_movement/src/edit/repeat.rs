//! `.`: making the last change again, with what was typed after it.

use keydo_buffer_search::LastSearch;
use keydo_core::history::RevisionId;
use keydo_core::tui::widget::editor::Editor;
use keydo_core::tui::widget::editor::recording::Recording;

use crate::block::Block;
use crate::block::char_at_column;
use crate::block::column_of;
use crate::block::width_at;
use crate::carets::Carets;
use crate::carets::Shape;
use crate::carets::carets;
use crate::carets::tab_width;
use crate::carets::with_text;
use crate::change::Change;
use crate::change::ChangeKind;
use crate::change::InsertAt;
use crate::change::Made;
use crate::change::VisualChange;
use crate::change::VisualCommand;
use crate::edit;
use crate::edit::operate::column;
use crate::edit::session::leave;
use crate::edit::session::start_insert;
use crate::engine::EditorCtx;
use crate::engine::revision;
use crate::engine::take_pending;
use crate::motion::Motion;
use crate::motion::Pattern;
use crate::operator::Target;
use crate::search::search_for_word;
use crate::state::Caret;
use crate::state::LINE_ENDS;
use crate::state::Pending;
use crate::state::shared;
use crate::text::Text;
use crate::visual::Selected;

/// What `.` does.
#[derive(Debug, Clone)]
pub(crate) struct LastChange {
    command: Command,
    /// What a `/` that is part of the command looked for, whatever was searched for since.
    search: Option<LastSearch>,
    typed: Option<Recording>,
}

#[derive(Debug, Clone, Copy)]
enum Command {
    Typed(Change),
    Visual(VisualChange, Extent),
}

/// How much was selected, to change as much again from the cursor. Columns are as drawn.
#[derive(Debug, Clone, Copy)]
enum Extent {
    /// To `column` of the line `lines` below, or on one line to `column` past the cursor.
    Chars {
        lines: usize,
        column: usize,
    },
    Lines {
        lines: usize,
    },
    /// Without a `width` it goes to the ends of its lines.
    Block {
        lines: usize,
        width: Option<usize>,
    },
}

impl Extent {
    fn of(text: Text, selected: &Selected, tab_width: usize) -> Self {
        let (carets, shape) = match selected {
            Selected::Block(block) => {
                let width = block.right.map(|right| right - block.left);
                return Self::Block { lines: block.last - block.first, width };
            }
            Selected::Carets(carets, shape) => (carets, *shape),
        };
        let caret = carets.all[carets.primary];
        let lines = text.line_of(caret.to()) - text.line_of(caret.from());
        if shape == Shape::Lines {
            return Self::Lines { lines };
        }
        let drawn_at = |pos| column_of(text, pos, tab_width);
        // The last column the last character covers, which can be wide.
        let last = drawn_at(caret.to());
        let last = last + width_at(text, caret.to(), last, tab_width).saturating_sub(1);
        let column = match caret.column {
            Some(LINE_ENDS) => LINE_ENDS,
            _ if lines == 0 => last - drawn_at(caret.from()),
            _ => last,
        };
        Self::Chars { lines, column }
    }

    /// As much from each of `carets`, or for a block from the primary one.
    fn at(self, text: Text, carets: &Carets, tab_width: usize) -> Selected {
        let last_line =
            |from: usize, lines: usize| (text.line_of(from) + lines).min(text.last_line());
        let to = |reach: &dyn Fn(usize) -> usize| {
            let caret = |caret: &Caret| {
                let column = Some(column(text, caret, tab_width));
                Caret { anchor: caret.cursor, cursor: reach(caret.cursor), column }
            };
            Carets { all: carets.all.iter().map(caret).collect(), primary: carets.primary }
        };
        match self {
            Self::Chars { lines, column } => {
                let end = |from: usize| {
                    let line = last_line(from, lines);
                    let start = if lines == 0 { column_of(text, from, tab_width) } else { 0 };
                    // Past the end of a shorter line, that end is taken too.
                    char_at_column(text, line, start.saturating_add(column), tab_width)
                };
                Selected::Carets(to(&end), Shape::Chars)
            }
            Self::Lines { lines } => {
                let end = |from| text.line_start(last_line(from, lines));
                Selected::Carets(to(&end), Shape::Lines)
            }
            Self::Block { lines, width } => {
                let Caret { cursor: from, column, .. } = carets.all[carets.primary];
                let left = column_of(text, from, tab_width);
                // After `$` it goes to the ends of its lines too, as in Neovim.
                let width = width.filter(|_| column != Some(LINE_ENDS));
                let right = width.map(|width| left + width);
                let first = text.line_of(from);
                let last = last_line(from, lines);
                Selected::Block(Block { first, last, left, right, tab_width })
            }
        }
    }
}

impl LastChange {
    fn new(command: Command) -> Self {
        Self { command, search: None, typed: None }
    }

    /// Typing at the cursor, which is all that is left of a change once the cursor went elsewhere.
    pub(crate) fn typing() -> Self {
        let kind = ChangeKind::Insert(InsertAt::Cursor);
        Self::new(Command::Typed(Change { kind, count: None, register: None }))
    }

    pub(crate) fn has_typed(&self) -> bool {
        self.typed.as_ref().is_some_and(|typed| !typed.is_empty())
    }

    /// Keeps what was typed.
    pub(crate) fn inserted(&mut self, typed: Recording) {
        if typed.moved_away() {
            *self = Self::typing();
        }
        self.typed = Some(typed);
    }

    /// How many times what was typed goes in, as `3i` says.
    pub(crate) fn copies(&self) -> usize {
        let count = match self.command {
            Command::Typed(Change { kind: ChangeKind::Insert(_), count, .. }) => count,
            Command::Visual(
                VisualChange { command: VisualCommand::Insert { .. }, count, .. },
                _,
            ) => count,
            _ => None,
        };
        count.unwrap_or(1)
    }

    /// Types it at the cursors, but for the first `done` of its copies.
    pub(crate) fn type_out(
        &self,
        editor: &mut Editor,
        ctx: &EditorCtx<'_>,
        done: usize,
        undo_to: RevisionId,
    ) {
        let config = ctx.config();
        let opens_line = matches!(
            self.command,
            Command::Typed(Change {
                kind: ChangeKind::Insert(InsertAt::NewLineBelow | InsertAt::NewLineAbove),
                ..
            })
        );
        let type_out = |editor: &mut Editor, times| {
            if let Some(typed) = &self.typed {
                editor.repeat(typed, times, &config.editor, ctx.runtime());
            }
        };
        if opens_line {
            for copy in done..self.copies() {
                if copy > 0 {
                    editor.open_line_below(1, &config.editor, ctx.runtime());
                }
                type_out(editor, 1);
            }
        } else {
            type_out(editor, self.copies().saturating_sub(done));
        }
        editor.drop_unused_indentation(ctx.runtime());
        editor.fold_undo_since(undo_to);
    }

    /// Finds again what its motion looks for, as its key would now. Gives whether there is
    /// anything to look for.
    fn look_again(&mut self, editor: &Editor, ctx: &mut EditorCtx<'_>) -> bool {
        let Command::Typed(Change { kind, .. }) = &mut self.command else { return true };
        let ChangeKind::Operate { target: Target::Motion(motion), .. } = kind else { return true };
        match motion {
            Motion::Search { pattern: Pattern::Typed, .. } => {
                if let Some(search) = self.search.clone() {
                    search.remember(&mut editor.document().buffer().write());
                }
            }
            Motion::Search { pattern: Pattern::Word { direction, whole }, .. } => {
                return search_for_word(editor, ctx, *direction, *whole);
            }
            Motion::FindAgain { find, .. } => {
                *find = shared(ctx, |state| state.last_find).unwrap_or(*find);
            }
            _ => {}
        }
        true
    }

    /// Makes the count and register those of the next time it is made, after `typed` before `.`.
    fn advance(&mut self, typed: Pending) {
        let register = match &mut self.command {
            Command::Typed(change) => {
                change.count = typed.count.or(change.count);
                &mut change.register
            }
            Command::Visual(change, _) => &mut change.register,
        };
        *register = match *register {
            // So that `"1p` and then `.` goes through the last deletes.
            Some(number @ '1'..='8') => char::from_u32(number as u32 + 1),
            named => named.or(typed.register),
        };
    }
}

/// Makes a change typed in normal mode.
pub(crate) fn make(editor: &mut Editor, ctx: &mut EditorCtx<'_>, change: Change) {
    let undo_to = revision(editor);
    let made = edit::make(editor, ctx, change, undo_to);
    let mut last = LastChange::new(Command::Typed(change));
    if let ChangeKind::Operate {
        target: Target::Motion(Motion::Search { pattern: Pattern::Typed, .. }),
        ..
    } = change.kind
    {
        last.search = LastSearch::of(&editor.document().buffer().read()).cloned();
    }
    settle(editor, ctx, last, made, undo_to);
}

/// Makes a change to a visual selection.
pub(crate) fn make_visual(
    editor: &mut Editor,
    ctx: &mut EditorCtx<'_>,
    change: VisualChange,
    selected: Selected,
) {
    let undo_to = revision(editor);
    let tab_width = tab_width(editor, ctx);
    let extent = with_text(editor, |text| Extent::of(text, &selected, tab_width));
    let made = edit::make_visual(editor, ctx, change, selected, undo_to);
    settle(editor, ctx, LastChange::new(Command::Visual(change, extent)), made, undo_to);
}

/// Keeps `last` for `.`, once insert mode ends if it goes there.
fn settle(
    editor: &mut Editor,
    ctx: &mut EditorCtx<'_>,
    last: LastChange,
    made: Made,
    undo_to: RevisionId,
) {
    match made {
        Made::Nothing => {}
        Made::Changed => shared(ctx, |state| state.last_change = Some(last)),
        Made::Inserting(entered) => start_insert(editor, ctx, undo_to, entered, last, None),
    }
}

/// Makes the last change again.
pub(crate) fn repeat(editor: &mut Editor, ctx: &mut EditorCtx<'_>) {
    let typed = take_pending(ctx);
    let Some(mut last) = shared(ctx, |state| state.last_change.clone()) else { return };
    last.advance(typed);
    if !last.look_again(editor, ctx) {
        return;
    }

    let undo_to = revision(editor);
    let made = match last.command {
        Command::Typed(change) => edit::make(editor, ctx, change, undo_to),
        Command::Visual(change, extent) => {
            let carets = carets(editor, ctx);
            let tab_width = tab_width(editor, ctx);
            let selected = with_text(editor, |text| extent.at(text, &carets, tab_width));
            edit::make_visual(editor, ctx, change, selected, undo_to)
        }
    };
    match made {
        Made::Nothing => return,
        Made::Changed => {}
        Made::Inserting(entered) => {
            last.type_out(editor, ctx, 0, undo_to);
            leave(editor, ctx, entered, last.has_typed(), undo_to);
        }
    }
    shared(ctx, |state| state.last_change = Some(last));
}
