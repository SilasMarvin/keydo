//! Copying, cutting and pasting through the system clipboard. With nothing selected, a copy or a
//! cut takes the cursor's whole line, and pasting it puts it above the line the cursor is on.

use keydo_clipboard::ClipboardTarget;
use keydo_clipboard::read_system_clipboard;
use keydo_clipboard::write_to_system_clipboard;
use keydo_core::Tendril;
use keydo_core::buffer::core::Buffer;
use keydo_core::context::CtxMut;
use keydo_core::context::Of;
use keydo_core::input::TextIntent;
use keydo_core::line_ending::line_end_char_index;
use keydo_core::line_ending::normalize_line_endings;
use keydo_core::selection::Range;
use keydo_core::selection::Selection;
use keydo_core::transaction::Transaction;
use keydo_core::tui::widget::editor::Editor;

use super::edit::replace_selection;
use super::editor_action;

editor_action!(
    Copy,
    "copy",
    "Copy",
    "Copy the selection, or the cursor's line, to the system clipboard.",
    "Clipboard",
    |editor, ctx| copy(editor, ctx)
);

editor_action!(
    Cut,
    "cut",
    "Cut",
    "Move the selection, or the cursor's line, to the system clipboard.",
    "Clipboard",
    |editor, ctx| {
        copy(editor, ctx);
        let transaction = {
            let buffer = editor.document().buffer().read();
            let selection = editor.document().selection();
            let cut: Vec<_> = if selects_nothing(selection) {
                lines(&buffer, selection).map(|line| line_to_cut(&buffer, line)).collect()
            } else {
                selection.iter().map(|range| (range.from(), range.to())).collect()
            };
            Transaction::delete(buffer.rope(), cut.into_iter())
        };
        editor.apply_change(transaction, ctx.runtime());
    }
);

editor_action!(
    Paste,
    "paste",
    "Paste",
    "Put the system clipboard's text in place of the selection.",
    "Clipboard",
    |editor, ctx| paste(editor, ctx)
);

/// The text last copied as a whole line, which nothing on the clipboard itself tells.
#[derive(Default)]
struct CopiedLine(Option<String>);

fn copy(editor: &Editor, ctx: &mut CtxMut<'_, Of<Editor>>) {
    let (content, whole_line) = {
        let buffer = editor.document().buffer().read();
        let selection = editor.document().selection();
        let text = buffer.rope().slice(..);
        if selects_nothing(selection) {
            let copied: String = lines(&buffer, selection)
                .map(|line| {
                    let end = line_end_char_index(&text, line);
                    let line = text.slice(text.line_to_char(line)..end);
                    format!("{line}{}", buffer.line_ending().as_str())
                })
                .collect();
            (copied, true)
        } else {
            let selected: Vec<_> = selection
                .iter()
                .filter(|range| !range.is_empty())
                .map(|range| range.fragment(text))
                .collect();
            (selected.join(buffer.line_ending().as_str()), false)
        }
    };
    if let Some(mut globals) = ctx.write_global_extensions() {
        globals.get_or_default::<CopiedLine>().0 = whole_line.then(|| content.clone());
    }
    write_to_system_clipboard(content, &mut ctx.in_window_mut(), ClipboardTarget::System);
}

fn paste(editor: &mut Editor, ctx: &mut CtxMut<'_, Of<Editor>>) {
    let text = read_system_clipboard(ctx, ClipboardTarget::System);
    if text.is_empty() {
        return;
    }
    let whole_line = ctx
        .read_global_extensions()
        .and_then(|globals| Some(globals.get::<CopiedLine>()?.0.as_ref() == Some(&text)))
        .unwrap_or(false);
    if !whole_line || !selects_nothing(editor.document().selection()) {
        let intent = TextIntent::Paste(text.into());
        replace_selection(editor, &intent, &ctx.config().editor, ctx.runtime());
        return;
    }

    let transaction = {
        let buffer = editor.document().buffer().read();
        let selection = editor.document().selection();
        let rope = buffer.rope();
        let pasted = Tendril::from(normalize_line_endings(&text, buffer.line_ending()).as_ref());
        let added = pasted.chars().count();
        let above: Vec<_> = lines(&buffer, selection).map(|line| rope.line_to_char(line)).collect();
        let moved = selection.clone().transform(|range| {
            let before = above.iter().filter(|start| **start <= range.head).count();
            Range::point(range.head + before * added)
        });
        let changes = above.iter().map(|start| (*start, *start, Some(pasted.clone())));
        Transaction::change(rope, changes).with_selection(moved)
    };
    editor.apply_change(transaction, ctx.runtime());
}

fn selects_nothing(selection: &Selection) -> bool {
    selection.iter().all(Range::is_empty)
}

/// The line of each cursor, once each.
fn lines(buffer: &Buffer, selection: &Selection) -> impl Iterator<Item = usize> {
    let mut lines: Vec<_> =
        selection.iter().map(|range| buffer.rope().char_to_line(range.head)).collect();
    lines.dedup();
    lines.into_iter()
}

/// The span that takes `line` away: with its line ending, or, for a last line without one, with
/// the ending before it.
fn line_to_cut(buffer: &Buffer, line: usize) -> (usize, usize) {
    let text = buffer.rope().slice(..);
    let (start, end) = (text.line_to_char(line), text.line_to_char(line + 1));
    if line_end_char_index(&text, line) == end && line > 0 {
        return (line_end_char_index(&text, line - 1), end);
    }
    (start, end)
}
