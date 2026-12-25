//! Insert mode, from the command that enters it to `Esc`, which one undo takes back.

use keydo_core::history::RevisionId;
use keydo_core::line_ending::normalize_line_endings;
use keydo_core::mode::ModeId;
use keydo_core::selection::Range;
use keydo_core::transaction::Assoc;
use keydo_core::tui::widget::editor::Editor;
use ropey::RopeSlice;

use crate::EditorInsert;
use crate::VimMovementPlugin;
use crate::carets::with_text;
use crate::change::InsertAt;
use crate::edit::Edit;
use crate::edit::apply;
use crate::edit::block::collapse;
use crate::edit::group;
use crate::edit::registers::read_register;
use crate::edit::repeat::LastChange;
use crate::edit::set_points;
use crate::engine::EditorCtx;
use crate::engine::finish_at;
use crate::engine::revision;
use crate::engine::set_mode;
use crate::motion::prev_word;
use crate::state::Entered;
use crate::state::InsertSession;
use crate::state::shared;
use crate::state::window;
use crate::text::Text;

/// Puts the cursors where `at` starts typing, on a new line when it opens one.
pub(crate) fn place_insert(
    editor: &mut Editor,
    ctx: &EditorCtx<'_>,
    at: InsertAt,
    cursors: &[usize],
    primary: usize,
) {
    let places = with_text(editor, |text| {
        let place = |from: &usize| {
            let line = text.line_of(*from);
            match at {
                InsertAt::AfterCursor if !text.is_line_end(*from) => text.next(*from),
                InsertAt::FirstNonBlank => text.indent_end(line),
                InsertAt::LineEnd => text.line_end(line),
                _ => *from,
            }
        };
        cursors.iter().map(place).collect()
    });
    set_points(editor, places, primary);
    let config = ctx.config();
    match at {
        InsertAt::NewLineBelow => editor.open_line_below(1, &config.editor, ctx.runtime()),
        InsertAt::NewLineAbove => editor.open_line_above(1, &config.editor, ctx.runtime()),
        _ => {}
    }
}

fn insert_at_cursors(editor: &mut Editor, ctx: &EditorCtx<'_>, text: &str) {
    if text.is_empty() {
        return;
    }
    let selection = editor.document().selection();
    let (primary, at) = (selection.primary_index(), selection.iter().map(|range| range.head));
    let at: Vec<usize> = at.collect();
    let edits = at.iter().map(|at| (*at, *at, Some(text.into()))).collect();
    let cursors = apply(editor, ctx, edits, &at, Assoc::After);
    set_points(editor, cursors, primary);
}

/// Starts insert mode at the editor's cursors.
pub(crate) fn start_insert(
    editor: &mut Editor,
    ctx: &mut EditorCtx<'_>,
    undo_to: RevisionId,
    entered: Entered,
    change: LastChange,
    before: Option<LastChange>,
) {
    let buffer = editor.document().buffer().read().id();
    let began = revision(editor);
    let session = InsertSession { buffer, undo_to, began, entered, change, before };
    editor.start_recording::<VimMovementPlugin>();
    window(ctx, |state| state.insert = Some(session));
    set_mode::<EditorInsert>(ctx);
}

/// Leaves insert mode.
pub(crate) fn exit_insert(editor: &mut Editor, ctx: &mut EditorCtx<'_>) {
    let Some(mut session) = take_session(editor, ctx) else {
        step_back(editor, ctx);
        return;
    };
    let has_typed = revision(editor) != session.began;
    if session.change.copies() > 1 {
        take_typed(editor, &mut session.change);
        session.change.type_out(editor, ctx, 1, session.undo_to);
    }
    leave(editor, ctx, session.entered, has_typed, session.undo_to);
    // `finish_insert` takes it once other plugins have made their last edits to what was typed.
    window(ctx, |state| state.insert = Some(session));
}

/// Keeps the change insert mode was part of for `.`, once the mode was left and what other plugins
/// did about it is done.
pub(crate) fn finish_insert(editor: &mut Editor, ctx: &mut EditorCtx<'_>) {
    if ctx.mode() == ModeId::of::<EditorInsert>() {
        return;
    }
    if let Some(session) = take_session(editor, ctx) {
        let last = finished(editor, session);
        shared(ctx, |state| state.last_change = Some(last));
    }
}

/// The change a session made, or the one before when an arrow key was the last thing done.
fn finished(editor: &mut Editor, session: InsertSession) -> LastChange {
    let InsertSession { mut change, before, .. } = session;
    take_typed(editor, &mut change);
    before.filter(|_| !change.has_typed()).unwrap_or(change)
}

fn take_typed(editor: &mut Editor, change: &mut LastChange) {
    if let Some(typed) = editor.stop_recording::<VimMovementPlugin>() {
        change.inserted(typed);
    }
}

/// Goes to normal mode after typing, as `Esc` does.
pub(crate) fn leave(
    editor: &mut Editor,
    ctx: &mut EditorCtx<'_>,
    entered: Entered,
    has_typed: bool,
    undo_to: RevisionId,
) {
    if entered == Entered::Change && !has_typed {
        drop_unused_indent(editor, ctx);
    }
    step_back(editor, ctx);
    let home = match entered {
        Entered::Block { home } => Some(home.filter(|_| has_typed)),
        _ => None,
    };
    if let Some(home) = home {
        collapse(editor, home);
    }
    group(editor, undo_to, home.is_some());
}

/// Moves the cursors in insert mode as `go` does, and if they moved starts the insert over.
pub(crate) fn move_in_insert(
    editor: &mut Editor,
    ctx: &mut EditorCtx<'_>,
    go: impl FnOnce(&mut Editor, &mut EditorCtx<'_>),
) {
    let heads = |editor: &Editor| -> Vec<usize> {
        editor.document().selection().iter().map(|range| range.head).collect()
    };
    let before = heads(editor);
    go(editor, ctx);
    if heads(editor) == before {
        return;
    }
    restart_insert(editor, ctx);
}

/// Ends what one undo takes back and `.` repeats, and goes on inserting.
pub(crate) fn restart_insert(editor: &mut Editor, ctx: &mut EditorCtx<'_>) {
    let mut last = None;
    if let Some(session) = take_session(editor, ctx) {
        let blockwise = matches!(session.entered, Entered::Block { .. });
        group(editor, session.undo_to, blockwise);
        if blockwise {
            let cursor = editor.document().selection().primary().head;
            set_points(editor, vec![cursor], 0);
        }
        last = Some(finished(editor, session));
    }
    let undo_to = revision(editor);
    start_insert(editor, ctx, undo_to, Entered::Insert, LastChange::typing(), last);
}

/// Ends the insert session, if the editor still shows its buffer.
fn take_session(editor: &Editor, ctx: &mut EditorCtx<'_>) -> Option<InsertSession> {
    let shown = editor.document().buffer().read().id();
    window(ctx, |state| state.insert.take()).filter(|session| session.buffer == shown)
}

/// Empties the lines `c` left only the indentation of, once nothing was typed after it.
fn drop_unused_indent(editor: &mut Editor, ctx: &EditorCtx<'_>) {
    let selection = editor.document().selection().clone();
    let edits: Vec<Edit> = with_text(editor, |text| {
        let edit = |range: &Range| {
            let line = text.line_of(range.head);
            let (start, end) = (text.line_start(line), text.line_end(line));
            (range.head == end && start < end && text.is_in_indent(end))
                .then_some((start, end, None))
        };
        selection.iter().filter_map(edit).collect()
    });
    let at: Vec<_> = selection.iter().map(|range| range.head).collect();
    let cursors = apply(editor, ctx, edits, &at, Assoc::Before);
    set_points(editor, cursors, selection.primary_index());
}

/// Goes to normal mode with each cursor on the character before it.
fn step_back(editor: &mut Editor, ctx: &mut EditorCtx<'_>) {
    let selection = editor.document().selection().clone();
    let cursors: Vec<_> = with_text(editor, |text| {
        let back = |range: &Range| {
            if text.is_line_start(range.head) { range.head } else { text.prev(range.head) }
        };
        selection.iter().map(back).collect()
    });
    finish_at(editor, ctx, cursors, selection.primary_index());
}

/// Inserts a register's text while in insert mode.
pub(crate) fn insert_register(editor: &mut Editor, ctx: &mut EditorCtx<'_>, name: char) {
    let Some(yanked) = read_register(ctx, Some(name)) else { return };
    let line_ending = editor.document().buffer().read().line_ending();
    let text = normalize_line_endings(&yanked.text(), line_ending).into_owned();
    insert_at_cursors(editor, ctx, &text);
}

/// Where `Ctrl+w` in insert mode deletes back to.
pub(crate) fn word_back(text: RopeSlice<'_>, pos: usize) -> usize {
    let text = Text::new(text).while_typing();
    let line_start = line_back(text.slice(), pos);
    prev_word(text, pos, 1, false).map_or(line_start, |start| start.max(line_start))
}

/// Where `Ctrl+u` in insert mode deletes back to.
pub(crate) fn line_back(text: RopeSlice<'_>, pos: usize) -> usize {
    let text = Text::new(text).while_typing();
    let line_start = text.line_start(text.line_of(pos));
    // At a line's start there is only the line end before it to take.
    if pos == line_start { text.prev(pos) } else { line_start }
}
