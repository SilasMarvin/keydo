use std::sync::Arc;
use std::sync::OnceLock;

use ropey::Rope;
use smallvec::SmallVec;

use super::*;
use crate::buffer::core::Buffer;
use crate::buffer::shared::SharedBuffer;
use crate::history::RevisionId;
use crate::indent::IndentStyle;
use crate::indent::skip_without_grammar;
use crate::input::TextIntent;
use crate::mark::MarkNamespace;
use crate::mode::ModeId;
use crate::tui::widget::editor::NoopEditorMovementFactory;
use crate::tui::widget::editor::movement::EditorMovementFactory;
use crate::tui::widget::editor::movement::EditorView;
use crate::window::WindowId;

const WINDOW: WindowId = 3;

fn runtime() -> &'static GlobalRuntime {
    static RUNTIME: OnceLock<GlobalRuntime> = OnceLock::new();
    RUNTIME.get_or_init(|| GlobalRuntime::built_in().expect("the built-in runtime loads"))
}

/// An editor over `text`, cursors written `|`, in `language`; `None`, after saying so, when the
/// language's grammar isn't built.
fn editor(language: Option<&str>, text: &str) -> Option<Editor> {
    let mut plain = String::new();
    let mut ranges: SmallVec<[Range; 1]> = SmallVec::new();
    for ch in text.chars() {
        match ch {
            '|' => ranges.push(Range::point(plain.chars().count())),
            ch => plain.push(ch),
        }
    }
    let languages = runtime().languages();
    let mut builder = Buffer::builder().from_rope("indenting", Rope::from(plain.as_str()));
    if let Some(language) = language {
        let id = languages.language_for_name(language).expect("a built-in language");
        builder = builder.with_language(id).with_languages(languages);
    }
    let buffer = builder.build().expect("a memory buffer builds");
    if let Some(language) = language
        && buffer.language().and_then(|state| state.syntax.as_ref()).is_none()
    {
        skip_without_grammar(language);
        return None;
    }
    let mut editor = Editor::new(
        SharedBuffer::new(buffer),
        NoopEditorMovementFactory.create(),
        Arc::default(),
        WINDOW,
    );
    if !ranges.is_empty() {
        editor.set_selection(Selection::new(ranges, 0));
    }
    Some(editor)
}

/// The editor's text with a `|` at each range's head.
fn show(editor: &Editor) -> String {
    let buffer = editor.document.buffer.read();
    let mut text = buffer.rope.to_string();
    let mut heads: Vec<usize> =
        editor.document.selection().iter().map(|range| range.head).collect();
    heads.sort_unstable();
    for head in heads.into_iter().rev() {
        text.insert(buffer.rope.char_to_byte(head), '|');
    }
    text
}

/// Hands the editor `intent` the way an insert-mode movement does.
fn input(editor: &mut Editor, intent: TextIntent) {
    let edit = {
        let buffer = editor.document.buffer.read();
        let config = EditorConfig::default();
        let view = EditorView {
            buffer: &buffer,
            selection: editor.document.selection(),
            editor: &config,
            languages: runtime().languages(),
            epoch: buffer.history.mutation_epoch(),
            mode: ModeId::new("test.insert"),
            replaces_selection: editor.replaces_selection(),
        };
        view.edit(&intent)
    };
    if let Some(edit) = edit {
        assert!(editor.apply_input(&edit, runtime()), "the editor takes {intent:?}");
    }
}

fn revision(editor: &Editor) -> RevisionId {
    editor.document.buffer.read().history.current_revision()
}

const INSERT: ModeId = ModeId::new("test.insert");
const NORMAL: ModeId = ModeId::new("test.normal");

/// Settles the editor in `mode`; whether that ended an insert session's auto-indentation.
fn settle(editor: &mut Editor, mode: ModeId) -> bool {
    let ended = {
        let buffer = editor.document.buffer.read();
        let epoch = buffer.history.mutation_epoch();
        editor.auto_indent.take_ended(mode, &buffer.rope, epoch).map(|txn| (txn, epoch))
    };
    ended.is_some_and(|(txn, epoch)| editor.amend_last_edit(&txn, epoch, false, runtime()))
}

/// Settles the editor in the typing mode, then in another; whether that emptied auto-indentation.
fn leave(editor: &mut Editor) -> bool {
    assert!(!settle(editor, INSERT), "settling in the typing mode ends nothing");
    settle(editor, NORMAL)
}

fn config() -> EditorConfig {
    EditorConfig::default()
}

#[test]
fn enter_indents_the_new_line_in_one_undo_step() {
    let Some(mut editor) = editor(Some("rust"), "fn a() {|}\n") else { return };
    let before = revision(&editor);

    input(&mut editor, TextIntent::Enter);
    assert_eq!(show(&editor), "fn a() {\n    |\n}\n");

    assert!(editor.undo(runtime()));
    assert_eq!(show(&editor), "fn a() {|}\n");
    assert_eq!(revision(&editor), before, "newline and indentation were one revision");
}

#[test]
fn enter_uses_the_buffers_line_ending() {
    let Some(mut editor) = editor(None, "a|\r\nb\r\n") else { return };
    input(&mut editor, TextIntent::Enter);
    assert_eq!(show(&editor), "a\r\n|\r\nb\r\n");
}

#[test]
fn tab_and_backspace_step_by_the_buffers_indentation() {
    let Some(mut editor) = editor(None, "a\n  b\n|\n") else { return };
    input(&mut editor, TextIntent::Tab);
    assert_eq!(show(&editor), "a\n  b\n  |\n", "the buffer indents by two");
    input(&mut editor, TextIntent::Tab);
    input(&mut editor, TextIntent::Backspace);
    assert_eq!(show(&editor), "a\n  b\n  |\n");
}

#[test]
fn leaving_an_untouched_opened_line_empties_it_without_an_undo_step() {
    let Some(mut editor) = editor(Some("rust"), "fn a() |{\n}\n") else { return };
    let before = revision(&editor);

    editor.open_line_below(1, &config(), runtime());
    assert_eq!(show(&editor), "fn a() {\n    |\n}\n");
    let opened = revision(&editor);
    assert!(leave(&mut editor));
    assert_eq!(show(&editor), "fn a() {\n|\n}\n");
    assert_eq!(revision(&editor), opened, "the opened line's own revision");

    assert!(editor.undo(runtime()));
    assert_eq!(show(&editor), "fn a() |{\n}\n");
    assert_eq!(revision(&editor), before, "one undo takes back the line and its emptying");
    assert!(editor.redo(runtime()));
    assert_eq!(show(&editor), "fn a() {\n|\n}\n");
}

#[test]
fn leaving_an_untouched_entered_line_empties_it() {
    let Some(mut editor) = editor(Some("rust"), "fn a() {|\n}\n") else { return };
    input(&mut editor, TextIntent::Enter);
    assert!(leave(&mut editor));
    assert_eq!(show(&editor), "fn a() {\n|\n}\n");
}

#[test]
fn an_opened_line_at_the_end_of_the_buffer_is_emptied_too() {
    let Some(mut editor) = editor(Some("python"), "def f():\n    |y = 1") else { return };
    editor.open_line_below(1, &config(), runtime());
    assert!(leave(&mut editor));
    assert_eq!(show(&editor), "def f():\n    y = 1\n|");
}

#[test]
fn a_line_typed_on_keeps_its_indentation() {
    let Some(mut editor) = editor(Some("rust"), "fn a() |{\n}\n") else { return };
    editor.open_line_below(1, &config(), runtime());
    input(&mut editor, TextIntent::Insert("x".into()));
    input(&mut editor, TextIntent::Backspace);
    assert!(!leave(&mut editor));
    assert_eq!(show(&editor), "fn a() {\n    |\n}\n");
}

#[test]
fn moving_off_a_line_and_back_keeps_its_indentation() {
    let Some(mut editor) = editor(Some("rust"), "fn a() {|\n}\n") else { return };
    input(&mut editor, TextIntent::Enter);
    let entered = editor.document.selection().clone();
    editor.set_selection(Selection::point(0));
    assert!(!settle(&mut editor, INSERT));
    editor.set_selection(entered);
    input(&mut editor, TextIntent::Insert("x".into()));
    assert_eq!(show(&editor), "fn a() {\n    x|\n}\n");
}

#[test]
fn typing_elsewhere_empties_a_line_left_behind_in_the_typing_step() {
    let Some(mut editor) = editor(Some("rust"), "fn a() {|\n}\n") else { return };
    input(&mut editor, TextIntent::Enter);
    editor.set_selection(Selection::point(0));
    assert!(!settle(&mut editor, INSERT));
    let entered = revision(&editor);

    input(&mut editor, TextIntent::Insert("x".into()));
    assert_eq!(show(&editor), "x|fn a() {\n\n}\n");
    assert_ne!(revision(&editor), entered, "a step of its own, with the typing");
    assert!(editor.undo(runtime()));
    assert_eq!(show(&editor), "|fn a() {\n    \n}\n");
}

#[test]
fn leaving_after_moving_along_the_line_empties_it() {
    let Some(mut editor) = editor(Some("rust"), "fn a() {|\n}\n") else { return };
    input(&mut editor, TextIntent::Enter);
    let line = "fn a() {\n".len();
    editor.set_selection(Selection::point(line + 2));
    assert!(leave(&mut editor));
    assert_eq!(show(&editor), "fn a() {\n|\n}\n");
}

#[test]
fn an_editor_a_jump_puts_in_place_empties_the_line_the_old_one_indented() {
    let Some(mut editor) = editor(Some("rust"), "fn a() {|\n}\n") else { return };
    input(&mut editor, TextIntent::Enter);
    assert!(!settle(&mut editor, INSERT));
    let mut jumped = Editor::new(
        editor.document.buffer.clone(),
        NoopEditorMovementFactory.create(),
        Arc::default(),
        WINDOW,
    );
    jumped.take_over(&mut editor);
    drop(editor);
    assert!(settle(&mut jumped, NORMAL));
    assert_eq!(jumped.document.buffer.read().rope.to_string(), "fn a() {\n\n}\n");
}

#[test]
fn typing_on_after_emptying_a_line_left_behind_is_one_undo_step() {
    let Some(mut editor) = editor(Some("rust"), "fn a() {|\n}\n") else { return };
    input(&mut editor, TextIntent::Enter);
    editor.set_selection(Selection::point(0));
    for ch in ["a", "b", "c"] {
        input(&mut editor, TextIntent::Insert(ch.into()));
    }
    assert_eq!(show(&editor), "abc|fn a() {\n\n}\n");
    assert!(editor.undo(runtime()));
    assert_eq!(show(&editor), "|fn a() {\n    \n}\n");
}

#[test]
fn opening_a_line_elsewhere_empties_a_line_left_behind() {
    let Some(mut editor) = editor(Some("rust"), "fn a() {|\n}\n") else { return };
    input(&mut editor, TextIntent::Enter);
    editor.set_selection(Selection::point(0));
    editor.open_line_above(1, &config(), runtime());
    assert_eq!(show(&editor), "|\nfn a() {\n\n}\n");
}

#[test]
fn typing_elsewhere_after_a_save_empties_a_line_left_behind_in_a_new_step() {
    let Some(mut editor) = editor(Some("rust"), "fn a() {|\n}\n") else { return };
    input(&mut editor, TextIntent::Enter);
    let saved = editor.document.buffer.write().history.seal_current();
    editor.set_selection(Selection::point(0));
    input(&mut editor, TextIntent::Insert("x".into()));
    assert_eq!(show(&editor), "x|fn a() {\n\n}\n");
    assert_ne!(revision(&editor), saved);
}

#[test]
fn an_edit_that_is_not_typed_leaves_a_line_left_behind() {
    let Some(mut editor) = editor(Some("rust"), "fn a() {|\n}\n") else { return };
    input(&mut editor, TextIntent::Enter);
    editor.set_selection(Selection::point(0));
    let change = {
        let buffer = editor.document.buffer.read();
        Transaction::change(&buffer.rope, [(0, 0, Some("x".into()))].into_iter())
    };
    assert!(editor.apply_change(change, runtime()));
    assert_eq!(show(&editor), "x|fn a() {\n    \n}\n");
}

#[test]
fn collapsing_cursors_keeps_the_lines_they_left_until_leaving() {
    let Some(mut editor) = editor(Some("rust"), "fn a() |{\n}\n") else { return };
    editor.open_line_below(3, &config(), runtime());
    let first = editor.document.selection().primary().head;
    editor.set_selection(Selection::point(first));
    assert!(!settle(&mut editor, INSERT));
    assert_eq!(show(&editor), "fn a() {\n    |\n    \n    \n}\n");
    assert!(settle(&mut editor, NORMAL), "leaving empties every line the session indented");
    assert_eq!(show(&editor), "fn a() {\n|\n\n\n}\n");
}

#[test]
fn the_session_is_the_mode_first_settled_in_after_indenting() {
    let Some(mut editor) = editor(Some("rust"), "fn a() |{\n}\n") else { return };
    editor.open_line_below(1, &config(), runtime());
    assert!(!settle(&mut editor, INSERT), "the first settle starts the session");
    assert!(!settle(&mut editor, INSERT));
    assert!(settle(&mut editor, NORMAL));
    assert_eq!(show(&editor), "fn a() {\n|\n}\n");
}

#[test]
fn leaving_lines_opened_at_many_cursors_empties_each() {
    let Some(mut editor) = editor(None, "  f|oo\n    b|ar\n") else { return };
    editor.open_line_below(1, &config(), runtime());
    assert_eq!(show(&editor), "  foo\n  |\n    bar\n    |\n");
    assert!(leave(&mut editor));
    assert_eq!(show(&editor), "  foo\n|\n    bar\n|\n");
}

#[test]
fn leaving_indentation_inserted_with_its_line_empties_it() {
    let Some(mut editor) = editor(Some("rust"), "fn a() {\n    b();   |\n}\n") else { return };
    input(&mut editor, TextIntent::Enter);
    assert_eq!(show(&editor), "fn a() {\n    b();\n    |\n}\n");
    assert!(leave(&mut editor), "after trimming the line above");
    assert_eq!(show(&editor), "fn a() {\n    b();\n|\n}\n");

    let Some(mut editor) = self::editor(Some("rust"), "fn a() {\n    |b();\n}\n") else {
        return;
    };
    editor.open_line_above(1, &config(), runtime());
    assert_eq!(show(&editor), "fn a() {\n    |\n    b();\n}\n");
    assert!(leave(&mut editor), "with the line ending after it");
    assert_eq!(show(&editor), "fn a() {\n|\n    b();\n}\n");
}

#[test]
fn leaving_an_empty_line_indented_by_append_empties_it() {
    let Some(mut editor) = editor(Some("rust"), "fn a() {\n|\n}\n") else { return };
    editor.insert_with_indent(LineEdge::End, &config(), runtime());
    assert_eq!(show(&editor), "fn a() {\n    |\n}\n");
    assert!(leave(&mut editor));
    assert_eq!(show(&editor), "fn a() {\n|\n}\n");

    let Some(mut editor) = self::editor(Some("rust"), "fn a() {\n|\n}\n") else { return };
    editor.insert_with_indent(LineEdge::End, &config(), runtime());
    input(&mut editor, TextIntent::Insert(" ".into()));
    input(&mut editor, TextIntent::Backspace);
    assert!(!leave(&mut editor), "typed on since");
}

#[test]
fn leaving_append_untouched_on_an_empty_line_leaves_no_undo_step() {
    let Some(mut editor) = editor(Some("rust"), "fn a() {\n|\n}\n") else { return };
    let saved = editor.document.buffer.write().history.seal_current();
    editor.document.buffer.write().history.mark_saved(saved);

    editor.insert_with_indent(LineEdge::End, &config(), runtime());
    assert!(leave(&mut editor));
    assert_eq!(show(&editor), "fn a() {\n|\n}\n");
    assert_eq!(revision(&editor), saved);
    assert!(!editor.document.buffer.read().history.is_modified());
    assert!(!editor.undo(runtime()), "nothing to undo");
}

#[test]
fn whitespace_typed_on_an_empty_line_stays() {
    let Some(mut editor) = editor(None, "a\n|\nb\n") else { return };
    input(&mut editor, TextIntent::Insert("    ".into()));
    assert!(!leave(&mut editor));

    let Some(mut editor) = self::editor(None, "a\n|\nb\n") else { return };
    input(&mut editor, TextIntent::Tab);
    assert!(!leave(&mut editor));
    assert_eq!(show(&editor), "a\n    |\nb\n");
}

#[test]
fn indentation_the_last_edit_did_not_insert_stays() {
    let Some(mut editor) = editor(None, "    |\nx\n") else { return };
    input(&mut editor, TextIntent::Insert("x".into()));
    input(&mut editor, TextIntent::Backspace);
    assert!(!leave(&mut editor));
    assert_eq!(show(&editor), "    |\nx\n");
}

#[test]
fn leaving_after_entering_twice_empties_the_last_line() {
    let Some(mut editor) = editor(Some("rust"), "fn a() {|\n}\n") else { return };
    input(&mut editor, TextIntent::Enter);
    input(&mut editor, TextIntent::Enter);
    assert!(leave(&mut editor));
    assert_eq!(show(&editor), "fn a() {\n\n|\n}\n");
}

#[test]
fn indentation_brought_back_by_redo_stays() {
    let Some(mut editor) = editor(Some("rust"), "fn a() {|\n}\n") else { return };
    input(&mut editor, TextIntent::Enter);
    assert!(editor.undo(runtime()));
    assert!(editor.redo(runtime()));
    assert!(!leave(&mut editor));
    assert_eq!(show(&editor), "fn a() {\n    |\n}\n");
}

#[test]
fn pasted_indentation_stays() {
    let Some(mut editor) = editor(None, "a|\n") else { return };
    let paste = {
        let buffer = editor.document.buffer.read();
        Transaction::insert(&buffer.rope, editor.document.selection(), "\n    ".into())
    };
    assert!(editor.apply_change(paste, runtime()));
    assert_eq!(show(&editor), "a\n    |\n");
    assert!(!leave(&mut editor));
}

#[test]
fn leaving_after_a_save_keeps_the_buffer_saved() {
    let Some(mut editor) = editor(Some("rust"), "fn a() {|\n}\n") else { return };
    input(&mut editor, TextIntent::Enter);
    let entered = revision(&editor);
    editor.document.buffer.write().history.seal_current();

    assert!(!leave(&mut editor));
    assert_eq!(show(&editor), "fn a() {\n    |\n}\n");
    assert_eq!(revision(&editor), entered);
}

#[test]
fn indentation_typed_on_then_dedented_stays() {
    let Some(mut editor) = editor(Some("python"), "def f():\n    x = 1|") else { return };
    input(&mut editor, TextIntent::Enter);
    assert_eq!(show(&editor), "def f():\n    x = 1\n    |");
    input(&mut editor, TextIntent::Insert("  ".into()));
    input(&mut editor, TextIntent::Backspace);
    assert!(!leave(&mut editor));
}

#[test]
fn a_line_dedented_to_nothing_is_left_alone() {
    let Some(mut editor) = editor(Some("python"), "def f():\n    x = 1|") else { return };
    input(&mut editor, TextIntent::Enter);
    input(&mut editor, TextIntent::Backspace);
    assert_eq!(show(&editor), "def f():\n    x = 1\n|");
    assert!(!leave(&mut editor));
}

#[test]
fn leaving_a_dedented_line_empties_it() {
    let Some(mut editor) = editor(Some("rust"), "fn a() {\n    if b {|\n    }\n}\n") else {
        return;
    };
    input(&mut editor, TextIntent::Enter);
    assert_eq!(show(&editor), "fn a() {\n    if b {\n        |\n    }\n}\n");
    input(&mut editor, TextIntent::Backspace);
    assert_eq!(show(&editor), "fn a() {\n    if b {\n    |\n    }\n}\n");
    assert!(leave(&mut editor));
    assert_eq!(show(&editor), "fn a() {\n    if b {\n|\n    }\n}\n");
}

#[test]
fn leaving_lines_opened_with_a_count_empties_each() {
    let Some(mut editor) = editor(Some("rust"), "fn a() |{\n}\n") else { return };
    editor.open_line_below(2, &config(), runtime());
    assert_eq!(show(&editor), "fn a() {\n    |\n    |\n}\n");
    assert!(leave(&mut editor));
    assert_eq!(show(&editor), "fn a() {\n|\n|\n}\n");
}

#[test]
fn leaving_a_changed_line_untouched_empties_it() {
    let Some(mut editor) = editor(Some("rust"), "fn a() {\n    b();\n}\n") else { return };
    let line = "fn a() {\n".len();
    editor.set_selection(Selection::single(line, line + "    b();\n".len()));
    editor.change_selection(&config(), runtime());
    assert_eq!(show(&editor), "fn a() {\n    |\n}\n");
    assert!(leave(&mut editor));
    assert_eq!(show(&editor), "fn a() {\n|\n}\n");
    assert!(editor.undo(runtime()));
    assert_eq!(editor.document.buffer.read().rope.to_string(), "fn a() {\n    b();\n}\n");
}

#[test]
fn indentation_kept_through_an_edit_from_elsewhere_stays() {
    let Some(mut editor) = editor(Some("rust"), "fn a() |{\n}\n") else { return };
    editor.open_line_below(1, &config(), runtime());
    let change = {
        let mut buffer = editor.document.buffer.write();
        let epoch = buffer.history.mutation_epoch();
        let change = Transaction::change(&buffer.rope, [(0, 0, Some("x".into()))].into_iter());
        buffer.apply(change.changes(), epoch, runtime().languages()).expect("applies");
        change
    };
    editor.follow([change.changes()]);
    let own = {
        let buffer = editor.document.buffer.read();
        Transaction::change(&buffer.rope, [(0, 0, Some("z".into()))].into_iter())
    };
    assert!(editor.apply_change(own, runtime()));

    assert!(editor.auto_indent.spans.is_empty(), "measured before the other edit");
    assert!(!leave(&mut editor));
    assert_eq!(show(&editor), "zxfn a() {\n    |\n}\n");
}

#[test]
fn undoing_an_amended_edit_brings_back_marks_the_amendment_deleted() {
    struct Spans;

    impl MarkNamespace for Spans {
        const NAME: &'static str = "test.spans";
        type Payload = ();
    }

    let Some(mut editor) = editor(None, "|abcd\n") else { return };
    input(&mut editor, TextIntent::Insert("x".into()));
    let cd = keydo_stdx::range::Range { start: 3, end: 5 };
    let mark = editor.document.buffer.write().marks.get_mut::<Spans>().insert(cd, ());
    let (txn, epoch) = {
        let buffer = editor.document.buffer.read();
        (
            Transaction::change(&buffer.rope, [(3, 5, None)].into_iter()),
            buffer.history.mutation_epoch(),
        )
    };
    assert!(editor.amend_last_edit(&txn, epoch, false, runtime()));

    assert!(editor.undo(runtime()));
    let buffer = editor.document.buffer.read();
    assert_eq!(buffer.rope.to_string(), "abcd\n");
    let range = buffer.marks.resolve(mark).expect("the mark lives").range;
    assert_eq!(range, keydo_stdx::range::Range { start: 2, end: 4 }, "back over `cd`");
}

#[test]
fn changing_whole_lines_opens_an_indented_line_in_their_place() {
    let Some(mut editor) = editor(Some("rust"), "fn main() {}\n// a comment\n") else { return };
    editor.set_selection(Selection::single(0, "fn main() {}\n".len()));
    let before = revision(&editor);

    editor.change_selection(&config(), runtime());
    assert_eq!(show(&editor), "|\n// a comment\n", "the comment is not continued");

    assert!(editor.undo(runtime()));
    assert_eq!(revision(&editor), before, "one undo takes back the change");
    assert_eq!(editor.document.buffer.read().rope.to_string(), "fn main() {}\n// a comment\n");
}

#[test]
fn changing_part_of_a_line_only_deletes() {
    let Some(mut editor) = editor(None, "hello world\n") else { return };
    editor.set_selection(Selection::single(0, 6));
    editor.change_selection(&config(), runtime());
    assert_eq!(show(&editor), "|world\n");
}

#[test]
fn smart_tab_moves_past_the_node_after_text() {
    let text = "fn foo() {\n    let result = if true {\n        \"yes\"\n    } else {\n        \"no|\"\n    }\n}\n";
    let Some(mut editor) = editor(Some("rust"), text) else { return };
    editor.smart_tab(&config(), runtime());
    let moved = "fn foo() {\n    let result = if true {\n        \"yes\"\n    } else {\n        \"no\"|\n    }\n}\n";
    assert_eq!(show(&editor), moved);
    editor.smart_tab(&config(), runtime());
    let again = "fn foo() {\n    let result = if true {\n        \"yes\"\n    } else {\n        \"no\"\n    }|\n}\n";
    assert_eq!(show(&editor), again);
}

#[test]
fn smart_tab_indents_after_only_whitespace() {
    let text = "fn foo() {\n    let result = if true {\n        \"yes\"\n    } else {\n        |\"no\"\n    }\n}\n";
    let Some(mut editor) = editor(Some("rust"), text) else { return };
    editor.smart_tab(&config(), runtime());
    let indented = "fn foo() {\n    let result = if true {\n        \"yes\"\n    } else {\n            |\"no\"\n    }\n}\n";
    assert_eq!(show(&editor), indented);
}

#[test]
fn smart_tab_moves_every_cursor_when_any_follows_text() {
    let text = "fn foo() {\n    let result = if true {\n        |\"yes\"\n    } else {\n        \"no|\"\n    }\n}\n";
    let Some(mut editor) = editor(Some("rust"), text) else { return };
    editor.smart_tab(&config(), runtime());
    let moved = "fn foo() {\n    let result = if true {\n        \"yes\"|\n    } else {\n        \"no\"|\n    }\n}\n";
    assert_eq!(show(&editor), moved);
}

#[test]
fn smart_tab_without_a_tree_inserts_a_tab() {
    let Some(mut editor) = editor(None, "ab|c\n") else { return };
    editor.smart_tab(&config(), runtime());
    assert_eq!(show(&editor), "ab  |c\n");
}

#[test]
fn insert_with_indent_moves_to_the_line_edge_or_indents() {
    let Some(mut editor) = editor(Some("rust"), "fn a() {\n|\n    b|();\n}\n") else { return };
    editor.insert_with_indent(LineEdge::Start, &config(), runtime());
    assert_eq!(show(&editor), "fn a() {\n    |\n    |b();\n}\n");

    let Some(mut editor) = self::editor(None, "  a|b\n") else { return };
    editor.insert_with_indent(LineEdge::End, &config(), runtime());
    assert_eq!(show(&editor), "  ab|\n", "nothing to indent, only a move");
}

#[test]
fn reindent_selection_fixes_the_lines_it_touches() {
    let messy = "fn foo() {\nlet x = 1;\n      if x > 0 {\n   x + 1\n} else {\n            x - 1\n   }\n}\n";
    let Some(mut editor) = editor(Some("rust"), messy) else { return };
    let end = editor.document.buffer.read().rope.len_chars();
    editor.set_selection(Selection::single(0, end));
    assert!(editor.reindent_selection(&config(), runtime()));
    assert_eq!(
        editor.document.buffer.read().rope.to_string(),
        "fn foo() {\n    let x = 1;\n    if x > 0 {\n        x + 1\n    } else {\n        x - 1\n    }\n}\n"
    );
    assert!(!editor.reindent_selection(&config(), runtime()), "nothing left to fix");

    let Some(mut editor) = self::editor(Some("rust"), "fn foo() {\nlet |x = 1;\nlet y = 2;\n}\n")
    else {
        return;
    };
    assert!(editor.reindent_selection(&config(), runtime()));
    assert_eq!(
        editor.document.buffer.read().rope.to_string(),
        "fn foo() {\n    let x = 1;\nlet y = 2;\n}\n",
        "only the cursor's line"
    );
}

#[test]
fn indent_uses_the_buffers_indentation() {
    let Some(mut editor) = editor(None, "a\n\tb\n|c\n") else { return };
    assert!(editor.indent(1, &config(), runtime()));
    assert_eq!(editor.document.buffer.read().rope.to_string(), "a\n\tb\n\tc\n");

    let Some(mut editor) = self::editor(None, "a\n  b\n    |c\n") else { return };
    editor.document.buffer.write().set_indent_override(Some(IndentStyle::spaces(2)));
    assert!(editor.unindent(1, &config(), runtime()));
    assert_eq!(editor.document.buffer.read().rope.to_string(), "a\n  b\n  c\n");
}

#[test]
fn join_selections_is_one_undo_step() {
    let Some(mut editor) = editor(Some("rust"), "/// |abc\n/// def\n") else { return };
    let before = revision(&editor);
    assert!(editor.join_selections(1, false, &config(), runtime()));
    assert_eq!(show(&editor), "/// |abc def\n");
    assert!(editor.undo(runtime()));
    assert_eq!(revision(&editor), before);
}

#[test]
fn enter_in_a_block_quote_continues_it() {
    let Some(mut editor) = editor(Some("markdown"), "> > a|\n") else { return };
    input(&mut editor, TextIntent::Enter);
    assert_eq!(show(&editor), "> > a\n> > |\n");
}

#[test]
fn enter_between_quote_markers_keeps_the_depth() {
    let Some(mut editor) = editor(Some("markdown"), "> |> a\n") else { return };
    input(&mut editor, TextIntent::Enter);
    assert_eq!(show(&editor), ">\n> |> a\n");
}
