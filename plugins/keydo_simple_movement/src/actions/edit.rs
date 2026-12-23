//! Editing by word and by line.

use keydo_core::config::EditorConfig;
use keydo_core::input::TextInsertConfig;
use keydo_core::input::TextIntent;
use keydo_core::movement::caret::delete_word_left;
use keydo_core::movement::caret::delete_word_right;
use keydo_core::runtime::GlobalRuntime;
use keydo_core::transaction::Transaction;
use keydo_core::tui::widget::editor::Editor;
use ropey::RopeSlice;

use super::editor_action;

editor_action!(
    DeleteWordLeft,
    "delete_word_left",
    "Delete Word Left",
    "Delete the selection, or back to the start of the word before the cursor.",
    "Editing",
    |editor, ctx| delete_to(editor, ctx.runtime(), delete_word_left)
);

editor_action!(
    DeleteWordRight,
    "delete_word_right",
    "Delete Word Right",
    "Delete the selection, or up to the end of the word after the cursor.",
    "Editing",
    |editor, ctx| delete_to(editor, ctx.runtime(), delete_word_right)
);

editor_action!(
    Indent,
    "indent",
    "Indent",
    "Indent the selected lines, or insert a tab when the selection is within one line.",
    "Editing",
    |editor, ctx| indent(editor, &ctx.config().editor, ctx.runtime())
);

editor_action!(
    Outdent,
    "outdent",
    "Outdent",
    "Take one level of indentation off the lines the selection touches.",
    "Editing",
    |editor, ctx| editor.unindent(1, &ctx.config().editor, ctx.runtime())
);

/// Deletes each range, or from a bare cursor to where `target` says.
fn delete_to(
    editor: &mut Editor,
    runtime: &GlobalRuntime,
    target: fn(RopeSlice<'_>, usize) -> usize,
) {
    let transaction = {
        let buffer = editor.document().buffer().read();
        let text = buffer.rope().slice(..);
        let deletions = editor.document().selection().iter().map(|range| {
            if !range.is_empty() {
                return (range.from(), range.to());
            }
            let to = target(text, range.head);
            (range.head.min(to), range.head.max(to))
        });
        Transaction::delete(buffer.rope(), deletions)
    };
    editor.apply_change(transaction, runtime);
}

fn indent(editor: &mut Editor, config: &EditorConfig, runtime: &GlobalRuntime) {
    let (any_selected, spans_lines) = {
        let buffer = editor.document().buffer().read();
        let text = buffer.rope();
        let ranges = editor.document().selection().ranges();
        (
            ranges.iter().any(|range| !range.is_empty()),
            ranges.iter().any(|it| text.char_to_line(it.from()) != text.char_to_line(it.to())),
        )
    };
    if spans_lines {
        editor.indent(1, config, runtime);
    } else if any_selected {
        replace_selection(editor, &TextIntent::Tab, config, runtime);
    } else {
        editor.insert_tab(1, config, runtime);
    }
}

/// Puts the text of `intent` in place of each range, with the cursor after it.
pub(super) fn replace_selection(
    editor: &mut Editor,
    intent: &TextIntent,
    config: &EditorConfig,
    runtime: &GlobalRuntime,
) {
    let transaction = {
        let buffer = editor.document().buffer().read();
        let insert = TextInsertConfig::new(buffer.line_ending(), buffer.indentation(config))
            .replacing_selection(true);
        intent.to_transaction(buffer.rope(), editor.document().selection(), insert)
    };
    if let Some(transaction) = transaction {
        editor.apply_change(transaction, runtime);
    }
}
