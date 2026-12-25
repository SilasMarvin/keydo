use std::sync::OnceLock;

use ropey::Rope;

use super::*;
use crate::buffer::core::Buffer;
use crate::buffer::shared::SharedBuffer;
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

fn at(cursors: &[usize]) -> Selection {
    Selection::new(cursors.iter().map(|at| selection::Range::point(*at)).collect(), 0)
}

/// An editor over `text`, recording at `cursor`.
fn recording(text: &str, cursor: usize) -> Editor {
    let buffer = Buffer::builder().from_rope("inserting", Rope::from(text)).build();
    let buffer = SharedBuffer::new(buffer.expect("a memory buffer builds"));
    let mut editor = Editor::new(buffer, NoopEditorMovementFactory.create(), WINDOW);
    editor.set_selection(at(&[cursor]));
    editor.record_insertion();
    editor
}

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
        view.edit(&intent).expect("an edit")
    };
    assert!(editor.apply_input(&edit, runtime()), "the editor takes {intent:?}");
}

fn type_text(editor: &mut Editor, text: &str) {
    for ch in text.chars() {
        input(editor, TextIntent::Insert(ch.to_string().into()));
    }
}

/// Puts `text` in place of `from..to`, as a completion does, with the cursor after it.
fn replace(editor: &mut Editor, from: usize, to: usize, text: &str) {
    let transaction = {
        let buffer = editor.document.buffer.read();
        let change = (from, to, (!text.is_empty()).then(|| text.into()));
        Transaction::change(&buffer.rope, [change].into_iter())
    };
    assert!(editor.apply_change(transaction, runtime()));
}

fn revision(editor: &Editor) -> RevisionId {
    editor.document.buffer.read().history.current_revision()
}

fn text(editor: &Editor) -> String {
    editor.document.buffer.read().rope.to_string()
}

/// What repeating `insertion` at `cursors` makes of `on`, checking that one undo takes it back.
fn repeated(insertion: &Insertion, on: &str, cursors: &[usize]) -> String {
    let mut editor = recording(on, 0);
    editor.end_insertion();
    editor.set_selection(at(cursors));
    let since = revision(&editor);
    editor.insert_again(insertion, &EditorConfig::default(), runtime());
    editor.drop_unused_indentation(runtime());
    editor.undo_as_one(since);
    let after = text(&editor);
    if after != on {
        assert!(editor.undo(runtime()));
        assert_eq!(text(&editor), on, "one undo takes it all back");
    }
    after
}

fn end(mut editor: Editor) -> Insertion {
    editor.end_insertion().expect("a recording")
}

#[test]
fn what_was_typed_goes_in_at_every_cursor() {
    let mut editor = recording("\n", 0);
    type_text(&mut editor, "abx");
    input(&mut editor, TextIntent::Backspace);
    type_text(&mut editor, "c");

    assert_eq!(repeated(&end(editor), "12\n34\n", &[0, 4]), "abc12\n3abc4\n");
}

#[test]
fn enter_and_tab_indent_for_where_they_are_repeated() {
    let mut editor = recording("a\n", 1);
    input(&mut editor, TextIntent::Enter);
    type_text(&mut editor, "b");
    assert_eq!(repeated(&end(editor), "    c\n", &[5]), "    c\n    b\n");

    let mut editor = recording("\n", 0);
    editor.insert_tab(1, &EditorConfig::default(), runtime());
    let insertion = end(editor);
    let (at_start, further) = (repeated(&insertion, "\n", &[0]), repeated(&insertion, "a\n", &[1]));
    assert_eq!(at_start.len(), further.len(), "to the same tab stop");
}

#[test]
fn deleting_past_the_start_deletes_there_again() {
    let mut editor = recording("one\n", 3);
    input(&mut editor, TextIntent::Backspace);
    type_text(&mut editor, "X");

    assert_eq!(repeated(&end(editor), "three\n", &[5]), "threX\n");
}

#[test]
fn a_completion_repeats_what_it_added() {
    let mut editor = recording("\n", 0);
    type_text(&mut editor, "fo");
    replace(&mut editor, 0, 2, "foobar");
    assert_eq!(repeated(&end(editor), "ba\n", &[2]), "bafoobar\n");

    // `fo` was there before, so only what follows it was inserted.
    let mut editor = recording("fo\n", 2);
    replace(&mut editor, 0, 2, "foobar");
    assert_eq!(repeated(&end(editor), "ba\n", &[2]), "baobar\n");
}

#[test]
fn text_a_completion_replaced_after_the_cursor_is_left_alone() {
    let mut editor = recording("foName\n", 2);
    replace(&mut editor, 0, 6, "foobar");

    assert_eq!(repeated(&end(editor), "(fo)\n", &[3]), "(foobar)\n");
}

#[test]
fn a_replacement_that_reaches_back_over_enter_is_repeated_as_text() {
    let mut editor = recording("        ab\n", 10);
    input(&mut editor, TextIntent::Enter);
    type_text(&mut editor, "en");
    // The indentation goes with what was typed after it.
    replace(&mut editor, 11, 21, "end");

    assert_eq!(repeated(&end(editor), "xyz\n", &[3]), "xyz\nend\n");
}

#[test]
fn going_back_into_what_was_inserted_repeats_the_text_it_came_to() {
    let mut editor = recording("\n", 0);
    replace(&mut editor, 0, 0, "f(a, b)");
    editor.select_to_replace(Selection::single(2, 3));
    type_text(&mut editor, "xy");
    editor.select_to_replace(Selection::single(6, 7));
    type_text(&mut editor, "z");

    let insertion = end(editor);
    assert!(!insertion.moved_away());
    assert_eq!(repeated(&insertion, "1\n", &[1]), "1f(xy, z)\n");
}

#[test]
fn going_elsewhere_counts_once_something_goes_in_there() {
    let mut editor = recording("one two\n", 0);
    type_text(&mut editor, "a");
    editor.set_selection(at(&[5]));
    let mut typed_on = recording("one two\n", 0);
    type_text(&mut typed_on, "a");
    typed_on.set_selection(at(&[5]));
    type_text(&mut typed_on, "b");

    let insertion = end(editor);
    assert!(!insertion.moved_away());
    assert_eq!(repeated(&insertion, "\n", &[0]), "a\n");
    let insertion = end(typed_on);
    assert!(insertion.moved_away());
    assert_eq!(repeated(&insertion, "\n", &[0]), "b\n");
}

#[test]
fn an_edit_elsewhere_is_no_part_of_it() {
    let mut editor = recording("use a;\nx\n", 8);
    type_text(&mut editor, "y");
    replace(&mut editor, 0, 0, "use b;\n");
    type_text(&mut editor, "z");

    assert_eq!(repeated(&end(editor), "\n", &[0]), "yz\n");
}

#[test]
fn trimming_what_was_there_before_is_no_part_of_it() {
    let mut editor = recording("foo   \n", 6);
    replace(&mut editor, 3, 6, "");

    let insertion = end(editor);
    assert!(insertion.is_empty());
}

#[test]
fn text_put_in_for_what_was_typed_counts_with_the_cursor_moved_back() {
    let mut editor = recording("q\n", 0);
    type_text(&mut editor, "\\al");
    editor.set_selection(at(&[2]));
    replace(&mut editor, 0, 3, "\u{2200}");

    assert_eq!(repeated(&end(editor), "\n", &[0]), "\u{2200}\n");
}

#[test]
fn undoing_while_inserting_repeats_what_is_left() {
    let mut editor = recording("\n", 0);
    type_text(&mut editor, "ab");
    input(&mut editor, TextIntent::Paste("cd".into()));
    assert!(editor.undo(runtime()));

    assert_eq!(repeated(&end(editor), "\n", &[0]), "ab\n");
}

#[test]
fn steps_that_cancel_out_leave_the_edit_before_alone() {
    let mut editor = recording("\n", 0);
    type_text(&mut editor, "a");
    input(&mut editor, TextIntent::Backspace);
    type_text(&mut editor, "b");
    let insertion = editor.end_insertion().expect("a recording");
    let mut editor = recording("\n", 0);
    editor.end_insertion();
    type_text(&mut editor, "kept ");
    let since = revision(&editor);

    editor.insert_again(&insertion, &EditorConfig::default(), runtime());
    editor.drop_unused_indentation(runtime());
    editor.undo_as_one(since);
    assert_eq!(text(&editor), "kept b\n");
    assert!(editor.undo(runtime()));
    assert_eq!(text(&editor), "kept \n");
}

#[test]
fn an_empty_line_left_behind_is_trimmed_without_losing_its_place() {
    let mut editor = recording("    a\n", 5);
    input(&mut editor, TextIntent::Enter);
    input(&mut editor, TextIntent::Enter);
    type_text(&mut editor, "b");
    editor.set_selection(at(&[7]));
    editor.set_selection(at(&[text(&editor).len() - 1]));
    let whole = text(&editor);
    type_text(&mut editor, "c");

    assert_eq!(text(&editor), whole.replace('b', "bc"));
    assert_eq!(repeated(&end(editor), "x\n", &[1]), "x\n\nbc\n");
}

/// Puts the cursor before the `)` and types `x`.
fn type_in_parentheses(editor: &mut Editor) {
    let close = text(editor).chars().position(|ch| ch == ')').expect("a parenthesis");
    editor.set_selection(at(&[close]));
    type_text(editor, "x");
}

fn insert_again(editor: &mut Editor, insertion: &Insertion) {
    let since = revision(editor);
    editor.insert_again(insertion, &EditorConfig::default(), runtime());
    editor.drop_unused_indentation(runtime());
    editor.undo_as_one(since);
}

#[test]
fn going_back_into_a_completion_leaves_what_it_completed_alone() {
    for typed in ["", "o"] {
        let mut editor = recording("fo\n", 2);
        type_text(&mut editor, typed);
        replace(&mut editor, 0, 2 + typed.len(), "foobar()");
        type_in_parentheses(&mut editor);

        let insertion = end(editor);
        assert!(!insertion.moved_away());
        assert_eq!(repeated(&insertion, "ba\n", &[2]), "baobar(x)\n");
    }
}

#[test]
fn enter_among_indentation_is_kept_with_the_text_it_came_to() {
    let mut editor = recording("    ab\n", 4);
    input(&mut editor, TextIntent::Enter);
    type_text(&mut editor, "fo");
    let typed_to = editor.document.selection().primary().head;
    replace(&mut editor, typed_to - 2, typed_to, "foobar()");
    type_in_parentheses(&mut editor);

    assert_eq!(repeated(&end(editor), "xy\n", &[2]), "xy\n    foobar(x)\n");
}

#[test]
fn typing_inside_what_an_edit_put_around_the_cursor_repeats_the_text_it_came_to() {
    let mut editor = recording("\n", 0);
    let parentheses = [(0, 0, Some("f()".into()))].into_iter();
    let transaction =
        Transaction::change(&Rope::from("\n"), parentheses).with_selection(Selection::point(2));
    assert!(editor.apply_change(transaction, runtime()));
    type_text(&mut editor, "x");

    assert_eq!(repeated(&end(editor), "\n", &[0]), "f(x)\n");
}

#[test]
fn undoing_and_redoing_go_back_to_what_was_recorded_then() {
    let mut editor = recording("    ab\n", 6);
    type_text(&mut editor, "x");
    let typed = |editor: &Editor| {
        let recorder = editor.recorder.as_ref().expect("a recording");
        recorder.recording.clone().finish(&editor.document.buffer.read().rope)
    };
    for intent in [TextIntent::Enter, TextIntent::Delete, TextIntent::Backspace] {
        input(&mut editor, intent);
        assert!(editor.undo(runtime()));
        assert_eq!(repeated(&typed(&editor), "cd\n", &[2]), "cdx\n");
    }
    input(&mut editor, TextIntent::Enter);
    type_text(&mut editor, "y");
    assert!(editor.undo(runtime()) && editor.undo(runtime()));
    assert!(editor.redo(runtime()) && editor.redo(runtime()));

    assert_eq!(repeated(&end(editor), "cd\n", &[2]), "cdx\ny\n", "Enter still indents");
}

#[test]
fn undoing_what_was_there_before_starts_over() {
    let mut editor = recording("\n", 0);
    type_text(&mut editor, "abc");
    editor.set_selection(at(&[3]));
    editor.record_insertion();
    assert!(editor.undo(runtime()));
    type_text(&mut editor, "q");

    let insertion = end(editor);
    assert!(insertion.moved_away());
    assert_eq!(repeated(&insertion, "wxyz\n", &[4]), "wxyzq\n");
}

#[test]
fn undoing_after_a_repeat_goes_back_to_before_it() {
    let mut editor = recording("\n", 0);
    type_text(&mut editor, "ab");
    input(&mut editor, TextIntent::Enter);
    let made = end(editor);
    let mut editor = recording("\n", 0);
    type_text(&mut editor, "1");
    insert_again(&mut editor, &made);
    type_text(&mut editor, "2");
    assert!(editor.undo(runtime()));
    assert_eq!(text(&editor), "1ab\n\n");

    assert_eq!(repeated(&end(editor), "\n", &[0]), "1ab\n\n");
}

/// Types over what `anchor..head` selects.
fn type_over(editor: &mut Editor, anchor: usize, head: usize, intent: TextIntent) {
    editor.select_to_replace(Selection::single(anchor, head));
    input(editor, intent);
}

#[test]
fn typing_over_a_selection_repeats_only_what_went_in() {
    for (anchor, head) in [(2, 4), (4, 2)] {
        let over = |intent: TextIntent| {
            let mut editor = recording("cdab\n", 0);
            editor.set_selection(Selection::single(anchor, head));
            editor.record_insertion();
            type_over(&mut editor, anchor, head, intent);
            editor
        };
        let mut editor = over(TextIntent::Insert("x".into()));
        type_text(&mut editor, "y");
        assert_eq!(repeated(&end(editor), "cdef\n", &[3]), "cdexyf\n");

        let mut editor = over(TextIntent::Insert("xy".into()));
        editor.set_selection(at(&[3]));
        type_text(&mut editor, "w");
        assert_eq!(repeated(&end(editor), "cdef\n", &[3]), "cdexwyf\n");

        let editor = over(TextIntent::Backspace);
        assert!(end(editor).is_empty(), "what was selected is deleted, and nothing before it");
    }
}

#[test]
fn typing_over_a_selection_past_what_was_typed_repeats_both() {
    for (anchor, head) in [(1, 3), (3, 1)] {
        let mut editor = recording("wxyz\n", 0);
        type_text(&mut editor, "a");
        type_over(&mut editor, anchor, head, TextIntent::Insert("q".into()));
        assert_eq!(text(&editor), "aqyz\n");

        let insertion = end(editor);
        assert!(!insertion.moved_away());
        assert_eq!(repeated(&insertion, "1\n", &[1]), "1aq\n");
    }
}

#[test]
fn deleting_what_another_cursor_selects_is_no_part_of_it() {
    let mut editor = recording("ab cd\n", 2);
    let selected = Selection::new(
        [selection::Range::point(2), selection::Range::new(3, 5)].into_iter().collect(),
        0,
    );
    editor.select_to_replace(selected);
    input(&mut editor, TextIntent::Backspace);

    assert_eq!(text(&editor), "ab \n");
    assert!(end(editor).is_empty());
}

#[test]
fn another_window_making_its_edits_one_undo_leaves_the_recording_right() {
    let mut editor = recording("\n", 0);
    let mut other =
        Editor::new(editor.document.buffer.clone(), NoopEditorMovementFactory.create(), WINDOW + 1);
    type_text(&mut editor, "abc");
    let since = revision(&editor);
    for text in ["one ", "two "] {
        let insert = Transaction::change(
            &other.document.buffer.read().rope.clone(),
            [(0, 0, Some(text.into()))].into_iter(),
        );
        let changes = insert.changes().clone();
        assert!(other.apply_change(insert, runtime()));
        editor.follow([&changes]);
    }
    other.undo_as_one(since);
    input(&mut editor, TextIntent::Paste("z".into()));
    assert!(editor.undo(runtime()));
    type_text(&mut editor, "y");

    assert_eq!(text(&editor), "two one abcy\n");
    assert_eq!(repeated(&end(editor), "\n", &[0]), "abcy\n");
}

#[test]
fn a_long_insert_is_kept_once_however_often_it_is_noted() {
    let mut editor = recording("\n", 0);
    for _ in 0..20_000 {
        input(&mut editor, TextIntent::Enter);
    }
    let recorder = editor.recorder.as_ref().expect("a recording");
    assert_eq!(recorder.left.len(), 20_000);
    let shared = |steps: &Steps| steps.0.as_ref().map(Arc::strong_count);
    let last = recorder.recording.steps.as_ref().expect("steps").0.as_ref().expect("a step");
    assert_eq!(shared(&last.1), Some(2), "by the step after it and how the recording stood");
    drop(editor);
}

#[test]
fn a_cursor_may_have_a_shape_of_its_own() {
    let mut editor = recording("    a\n", 5);
    for intent in
        [TextIntent::Insert("x".into()), TextIntent::Enter, TextIntent::Insert("y".into())]
    {
        input(&mut editor, intent);
        let head = editor.document.selection().primary().head;
        editor.document.set_selection(Selection::single(head + 1, head));
    }

    assert_eq!(repeated(&end(editor), "b\n", &[1]), "bx\ny\n", "Enter still indents");
}

#[test]
fn text_takes_the_line_endings_of_where_it_is_repeated() {
    let mut editor = recording("\n", 0);
    replace(&mut editor, 0, 0, "f(\n)");
    type_in_parentheses(&mut editor);
    let made = end(editor);
    let buffer = Buffer::builder().from_rope("crlf", Rope::from("a\r\n")).build();
    let buffer = SharedBuffer::new(buffer.expect("a memory buffer builds"));
    let mut editor = Editor::new(buffer, NoopEditorMovementFactory.create(), WINDOW);
    insert_again(&mut editor, &made);

    assert_eq!(text(&editor), "f(\r\nx)a\r\n");
}

#[test]
fn unused_indentation_stays_until_it_is_dropped() {
    let mut editor = recording("    a\n", 5);
    input(&mut editor, TextIntent::Enter);
    let made = end(editor);
    let mut editor = recording("    b\n", 5);
    editor.insert_again(&made, &EditorConfig::default(), runtime());
    assert_eq!(text(&editor), "    b\n    \n");

    editor.drop_unused_indentation(runtime());
    assert_eq!(text(&editor), "    b\n\n");
}

#[test]
fn a_jump_within_the_buffer_goes_on_recording() {
    let mut editor = recording("one\n", 3);
    type_text(&mut editor, "a");
    let mut shown =
        Editor::new(editor.document.buffer.clone(), NoopEditorMovementFactory.create(), WINDOW);
    shown.set_selection(at(&[4]));
    shown.take_over(&mut editor);
    type_text(&mut shown, "b");

    assert_eq!(repeated(&end(shown), "\n", &[0]), "ab\n");
}

#[test]
fn undoing_a_deletion_leaves_nothing_to_repeat() {
    let mut editor = recording("one\n", 3);
    input(&mut editor, TextIntent::Backspace);
    assert!(editor.undo(runtime()));

    assert!(end(editor).is_empty());
}

#[test]
fn what_is_inserted_again_while_recording_is_recorded() {
    let mut editor = recording("\n", 0);
    type_text(&mut editor, "abc");
    let abc = end(editor);
    let mut editor = recording("\n", 0);
    type_text(&mut editor, "1");
    insert_again(&mut editor, &abc);
    type_text(&mut editor, "2");
    assert_eq!(repeated(&end(editor), "\n", &[0]), "1abc2\n");

    let mut editor = recording("abcdef\n", 6);
    for _ in 0..6 {
        input(&mut editor, TextIntent::Backspace);
    }
    let deletes = end(editor);
    let mut editor = recording("\n", 0);
    type_text(&mut editor, "abcdef");
    editor.set_selection(at(&[2]));
    type_text(&mut editor, "x");
    editor.set_selection(at(&[7]));
    insert_again(&mut editor, &deletes);
    assert_eq!(repeated(&end(editor), "\n", &[0]), "a\n");
}

#[test]
fn deleting_again_takes_whole_graphemes() {
    let mut editor = recording("one\n", 3);
    input(&mut editor, TextIntent::Backspace);
    replace(&mut editor, 2, 2, "f()");
    type_in_parentheses(&mut editor);

    assert_eq!(repeated(&end(editor), "a\r\nb", &[3]), "af(x)b");
}

#[test]
fn cursors_close_together_delete_the_same_text_once() {
    let mut editor = recording("one\n", 3);
    input(&mut editor, TextIntent::Backspace);
    input(&mut editor, TextIntent::Backspace);
    replace(&mut editor, 1, 1, "f()");
    type_in_parentheses(&mut editor);

    assert_eq!(repeated(&end(editor), "abcd\n", &[2, 3]), "f(x)f(x)d\n");
}

#[test]
fn one_undo_takes_back_every_edit_of_a_repeat() {
    let mut editor = recording("\n", 0);
    type_text(&mut editor, "a");
    input(&mut editor, TextIntent::Enter);
    let insertion = end(editor);
    let mut editor = recording("  one two\n", 9);
    editor.end_insertion();
    let since = revision(&editor);
    replace(&mut editor, 6, 9, "");
    replace(&mut editor, 2, 5, "1");
    for _ in 0..2 {
        editor.insert_again(&insertion, &EditorConfig::default(), runtime());
        editor.drop_unused_indentation(runtime());
        editor.undo_as_one(since);
    }

    let after = text(&editor);
    assert!(editor.undo(runtime()));
    assert_eq!(text(&editor), "  one two\n");
    assert!(!editor.undo(runtime()), "nothing else was there to undo");
    assert!(editor.redo(runtime()));
    assert_eq!(text(&editor), after);
}

#[test]
fn typing_again_what_was_deleted_still_deletes_it_there() {
    let mut editor = recording("foo\n", 3);
    input(&mut editor, TextIntent::Backspace);
    replace(&mut editor, 2, 2, "obar()");
    type_in_parentheses(&mut editor);
    assert_eq!(repeated(&end(editor), "baz\n", &[3]), "baobar(x)\n");

    let mut editor = recording("foo\n", 3);
    for _ in 0..3 {
        input(&mut editor, TextIntent::Backspace);
    }
    replace(&mut editor, 0, 0, "f()");
    type_in_parentheses(&mut editor);
    assert_eq!(repeated(&end(editor), "bar\n", &[3]), "f(x)\n");
}

#[test]
fn inserting_text_alone_deletes_nothing_it_combines_with() {
    let mut editor = recording("\n", 0);
    type_text(&mut editor, "\u{1F1EB}");
    replace(&mut editor, 1, 1, "Z");

    assert_eq!(
        repeated(&end(editor), "\u{1F1EB}\u{1F1F7}\n", &[0]),
        "\u{1F1EB}Z\u{1F1EB}\u{1F1F7}\n"
    );
}

#[test]
fn an_edit_to_what_was_inserted_counts_with_the_cursor_elsewhere() {
    let mut editor = recording("\none\n", 0);
    type_text(&mut editor, "abc");
    editor.set_selection(at(&[6]));
    replace(&mut editor, 0, 3, "xyz");

    let insertion = end(editor);
    assert!(!insertion.moved_away());
    assert_eq!(repeated(&insertion, "1\n", &[1]), "1xyz\n");
}

#[test]
fn enter_indents_again_before_a_completion_that_replaced_text_after_the_cursor() {
    let mut editor = recording("aName\n", 1);
    input(&mut editor, TextIntent::Enter);
    type_text(&mut editor, "fo");
    let completed = [(2, 8, Some("foobar".into()))].into_iter();
    let transaction = Transaction::change(&Rope::from(text(&editor)), completed)
        .with_selection(Selection::point(8));
    assert!(editor.apply_change(transaction, runtime()));

    assert_eq!(repeated(&end(editor), "    c\n", &[5]), "    c\n    foobar\n");
}

#[test]
fn typing_over_what_an_edit_put_in_repeats_what_is_left() {
    let mut editor = recording("\n", 0);
    let selected = Selection::single(0, 3);
    let transaction =
        Transaction::change(&Rope::from("\n"), [(0, 0, Some("abc".into()))].into_iter())
            .with_selection(selected.clone());
    assert!(editor.apply_change(transaction, runtime()));
    editor.select_to_replace(selected);
    type_text(&mut editor, "x");

    assert_eq!(text(&editor), "x\n");
    assert_eq!(repeated(&end(editor), "\n", &[0]), "x\n");
}

/// After the comma before the cursor, or the text's start.
fn after_comma(text: RopeSlice<'_>, cursor: usize) -> usize {
    (0..cursor).rev().find(|&at| text.char(at) == ',').map_or(0, |comma| comma + 1)
}

fn delete_back(editor: &mut Editor) {
    editor.delete_back(after_comma, runtime());
}

#[test]
fn deleting_back_over_what_was_typed_takes_no_more_where_it_is_repeated() {
    let mut editor = recording("a,\n", 2);
    type_text(&mut editor, "bc");
    delete_back(&mut editor);
    type_text(&mut editor, "d");
    assert_eq!(text(&editor), "a,d\n");

    assert_eq!(repeated(&end(editor), "one\n", &[3]), "oned\n");
}

#[test]
fn deleting_back_over_what_was_there_before_looks_for_where_to_again() {
    let mut editor = recording("a,bc\n", 4);
    type_text(&mut editor, "d");
    delete_back(&mut editor);
    type_text(&mut editor, "e");
    assert_eq!(text(&editor), "a,e\n");

    assert_eq!(repeated(&end(editor), "one,two\na,x\n", &[7, 11]), "one,e\na,e\n");
}

#[test]
fn deleting_back_with_nothing_there_is_no_part_of_it() {
    let mut editor = recording("\n", 0);
    delete_back(&mut editor);

    assert!(end(editor).is_empty());
}

#[test]
fn deleting_back_inside_what_was_inserted_repeats_the_text_it_came_to() {
    let mut editor = recording("one,two\n", 7);
    replace(&mut editor, 7, 7, "f()");
    type_in_parentheses(&mut editor);
    delete_back(&mut editor);
    type_text(&mut editor, "y");
    assert_eq!(text(&editor), "one,y)\n");

    assert_eq!(repeated(&end(editor), "a,six\n", &[5]), "a,y)\n");
}

#[test]
fn deleting_back_to_after_the_cursor_deletes_nothing() {
    let mut editor = recording("ab,\n", 0);
    editor.set_selection(at(&[0, 3]));
    editor.record_insertion();
    editor.delete_back(|_, _| 2, runtime());

    assert_eq!(text(&editor), "ab\n", "only the second cursor has text to delete");
    assert_eq!(repeated(&end(editor), "c\n", &[1]), "c\n");
}
