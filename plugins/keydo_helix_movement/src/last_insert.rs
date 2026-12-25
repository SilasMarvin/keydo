//! The last insert, for `.` to make again.

use keydo_clipboard::yank_into_register;
use keydo_core::context::CtxMut;
use keydo_core::context::Of;
use keydo_core::graphemes::prev_grapheme_boundary;
use keydo_core::indent::LineEdge;
use keydo_core::mode::ModeId;
use keydo_core::selection::Range;
use keydo_core::tui::widget::editor::Editor;
use keydo_core::tui::widget::editor::insertion::Insertion;

use crate::EditorInsert;
use crate::actions::count;

/// How a key goes to where typing starts.
#[derive(Debug, Clone, Copy)]
pub(crate) enum InsertEntry {
    BeforeSelection,
    AfterSelection,
    LineEdge(LineEdge),
    Change { yanks: bool },
    LineBelow,
    LineAbove,
}

impl InsertEntry {
    fn go(self, editor: &mut Editor, ctx: &mut CtxMut<'_, Of<Editor>>, lines: u16) {
        let config = ctx.config();
        let (config, runtime) = (&config.editor, ctx.runtime());
        let selection = editor.document().selection().clone();
        match self {
            Self::BeforeSelection => {
                editor.set_selection(selection.transform(|range| Range::point(range.from())));
            }
            Self::AfterSelection => {
                editor.set_selection(selection.transform(|range| Range::point(range.to())));
            }
            Self::LineEdge(edge) => editor.insert_with_indent(edge, config, runtime),
            Self::Change { yanks } => {
                if yanks {
                    yank_into_register(editor, &mut ctx.global_mut());
                }
                editor.change_selection(config, ctx.runtime());
            }
            Self::LineBelow => editor.open_line_below(lines, config, runtime),
            Self::LineAbove => editor.open_line_above(lines, config, runtime),
        }
    }
}

#[derive(Debug, Clone)]
struct LastInsert {
    entry: InsertEntry,
    typed: Insertion,
}

/// The last insert of any window.
#[derive(Default)]
struct Last(Option<LastInsert>);

/// How the window's insert under way was entered.
#[derive(Default)]
struct Entered(Option<InsertEntry>);

/// Starts inserting, over as many new lines as the count says where `entry` opens them.
pub(crate) fn enter_insert(
    editor: &mut Editor,
    ctx: &mut CtxMut<'_, Of<Editor>>,
    entry: InsertEntry,
) {
    let lines = count(ctx.read_only());
    entry.go(editor, ctx, lines);
    editor.record_insertion();
    if let Some(mut extensions) = ctx.write_extensions() {
        extensions.get_or_default::<Entered>().0 = Some(entry);
    }
    let editor = ctx.handle();
    ctx.set_mode::<EditorInsert>(editor);
}

/// Keeps what was inserted for `.`, once insert mode was left and what other plugins did about it
/// is done.
pub(crate) fn finish_insert(editor: &mut Editor, ctx: &mut CtxMut<'_, Of<Editor>>) {
    if ctx.mode() == ModeId::of::<EditorInsert>() {
        return;
    }
    let entered = ctx
        .write_extensions()
        .and_then(|mut extensions| extensions.get_or_default::<Entered>().0.take());
    let (Some(entry), Some(typed)) = (entered, editor.end_insertion()) else { return };
    // The cursor having gone elsewhere, what entered insert mode is no part of what went in there.
    let entry = if typed.moved_away() { InsertEntry::BeforeSelection } else { entry };
    if let Some(mut extensions) = ctx.write_global_extensions() {
        extensions.get_or_default::<Last>().0 = Some(LastInsert { entry, typed });
    }
}

/// Makes the last insert again, `count` times.
pub(crate) fn repeat_insert(editor: &mut Editor, ctx: &mut CtxMut<'_, Of<Editor>>, count: u16) {
    let last = ctx
        .read_only()
        .read_global_extensions()
        .and_then(|extensions| extensions.get::<Last>()?.0.clone());
    let Some(LastInsert { entry, typed }) = last else { return };
    let since = editor.document().buffer().read().history().current_revision();
    for _ in 0..count {
        entry.go(editor, ctx, 1);
        editor.insert_again(&typed, &ctx.config().editor, ctx.runtime());
        editor.drop_unused_indentation(ctx.runtime());
        step_back(editor);
    }
    editor.undo_as_one(since);
}

/// Like helix, leaving insert mode moves the cursor one grapheme left, without crossing the start
/// of the line, and selects what it is on.
pub(crate) fn step_back(editor: &mut Editor) {
    let selection = {
        let buffer = editor.document().buffer().read();
        let text = buffer.rope().slice(..);
        let back = editor.document().selection().clone().transform(|range| {
            let pos = range.cursor(text);
            let line_start = text.line_to_char(text.char_to_line(pos));
            Range::point(prev_grapheme_boundary(text, pos).max(line_start))
        });
        back.min_width_1(text)
    };
    editor.set_selection(selection);
}
