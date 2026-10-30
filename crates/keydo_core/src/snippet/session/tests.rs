use std::sync::Arc;

use super::*;
use crate::config::EditorConfig;
use crate::input::TextIntent;
use crate::test::runtime;
use crate::test::runtime::NoopDispatchSink;
use crate::test::runtime::Stage;

fn stage(text: &str) -> Stage {
    let buffer = Buffer::from_rope_with_source(
        BufferSource::Memory { name: "snippet".into() },
        Rope::from_str(text),
        None,
    );
    Stage::new(runtime::env(EditorConfig::default()), buffer, Arc::new(NoopDispatchSink))
}

fn editor_id(stage: &Stage) -> WidgetId {
    stage.window().main_widget_info().id.widget_id()
}

/// Runs `run` on the stage's editor, as an action on it runs.
fn on_editor<R>(
    stage: &mut Stage,
    run: impl FnOnce(&mut Editor, &mut dyn ExecutionContext) -> R,
) -> R {
    let id = editor_id(stage);
    stage
        .act_on(id, |widget, ctx| {
            run(widget.as_any_mut().downcast_mut::<Editor>().expect("the editor"), ctx)
        })
        .expect("the editor")
}

/// Applies `changes` through the stage's editor, the one at `at` inserting `snippet`.
fn insert_with(stage: &mut Stage, changes: Vec<Change>, at: usize, snippet: &str) -> bool {
    let (snippet, id) = (Snippet::parse(snippet), editor_id(stage));
    on_editor(stage, |editor, ctx| insert(editor, id, changes, at, &snippet, ctx))
}

fn insert_at(stage: &mut Stage, start: usize, end: usize, snippet: &str) {
    assert!(insert_with(stage, vec![(start, end, None)], 0, snippet));
}

fn text(stage: &Stage) -> String {
    stage.env().buffers.get_from_handle(stage.buffer()).read().rope.to_string()
}

/// The editor's selection, as `(anchor, head)` pairs.
fn selected(stage: &mut Stage) -> Vec<(usize, usize)> {
    on_editor(stage, |editor, _| {
        editor.document.selection().iter().map(|range| (range.anchor, range.head)).collect()
    })
}

fn session_id(stage: &mut Stage) -> Option<WidgetId> {
    stage.handle(|ctx| {
        let window = ctx.current_window().expect("a window");
        window.iter_focus::<SnippetSession>().next().map(|(handle, _)| handle.id().widget_id())
    })
}

fn tab(stage: &mut Stage, forward: bool) {
    let id = session_id(stage).expect("a session");
    stage.act_on(id, |widget, ctx| {
        let session = widget.as_any_mut().downcast_mut::<SnippetSession>().expect("the session");
        let moved = if forward { session.next(id, &(), ctx) } else { session.prev(id, &(), ctx) };
        assert!(moved.is_ok());
    });
}

fn tabstop_marks(stage: &Stage) -> usize {
    let buffer = stage.env().buffers.get_from_handle(stage.buffer());
    let buffer = buffer.read();
    buffer.marks.get::<Tabstops>().map_or(0, |tree| tree.len())
}

#[test]
fn a_snippet_goes_in_with_its_first_tabstop_selected_and_a_session_over_it() {
    let mut stage = stage("x\n");

    insert_at(&mut stage, 1, 1, "compute(${1:first}, ${2:second})$0");

    assert_eq!(text(&stage), "xcompute(first, second)\n");
    assert_eq!(selected(&mut stage), [(9, 14)]);
    assert!(session_id(&mut stage).is_some());
}

#[test]
fn typing_replaces_each_placeholder_and_the_last_tab_ends_the_session() {
    let mut stage = stage("\n");
    insert_at(&mut stage, 0, 0, "f(${1:a}, ${2:b})$0;");

    stage.type_text("x");
    tab(&mut stage, true);
    stage.type_text("yz");
    tab(&mut stage, true);

    assert_eq!(text(&stage), "f(x, yz);\n");
    assert_eq!(selected(&mut stage), [(8, 8)]);
    assert!(session_id(&mut stage).is_none(), "the final cursor ends it");
    assert_eq!(tabstop_marks(&stage), 0, "and its marks go with it");
}

#[test]
fn shift_tab_goes_back_to_what_was_typed_in_a_tabstop() {
    let mut stage = stage("\n");
    insert_at(&mut stage, 0, 0, "f($1, $2)");
    stage.type_text("x");

    tab(&mut stage, true);
    tab(&mut stage, false);

    assert_eq!(selected(&mut stage), [(2, 3)]);
}

#[test]
fn a_tabstop_emptied_and_typed_into_again_keeps_what_was_typed() {
    let mut stage = stage("\n");
    insert_at(&mut stage, 0, 0, "f(${1:a}, ${2:b})");

    stage.type_text("x");
    stage.input(TextIntent::Backspace);
    stage.type_text("y");

    assert_eq!(text(&stage), "f(y, b)\n");
    assert!(session_id(&mut stage).is_some(), "still on its tabstop");
    tab(&mut stage, true);
    tab(&mut stage, false);
    assert_eq!(selected(&mut stage), [(2, 3)]);
}

#[test]
fn typing_against_the_next_tabstop_does_not_grow_into_it() {
    let mut stage = stage("\n");
    insert_at(&mut stage, 0, 0, "${1:a}${2:b}");

    stage.type_text("x");
    stage.type_text("y");
    tab(&mut stage, true);

    assert_eq!(selected(&mut stage), [(2, 3)], "just `b`");
}

#[test]
fn a_mirrored_tabstop_is_selected_everywhere_it_landed() {
    let mut stage = stage("\n");

    insert_at(&mut stage, 0, 0, "let ${1:x} = 1; $1 += 2;$0");

    assert_eq!(selected(&mut stage), [(4, 5), (11, 12)]);
}

#[test]
fn tabstops_move_with_edits_made_before_them() {
    let mut stage = stage("\n");
    insert_at(&mut stage, 0, 0, "f(${1:a}, ${2:b})");
    let buffer = stage.env().buffers.get_from_handle(stage.buffer());
    {
        let mut buffer = buffer.write();
        let change = Transaction::change(&buffer.rope, [(0, 0, Some("// \n".into()))].into_iter());
        let epoch = buffer.history.mutation_epoch();
        let loader = stage.env().runtime.syntax_loader();
        buffer.apply(change.changes(), epoch, loader).expect("applies");
    }
    stage.settle();

    tab(&mut stage, true);

    assert_eq!(selected(&mut stage), [(9, 10)]);
}

#[test]
fn a_snippet_lands_after_the_changes_put_in_before_it() {
    let mut stage = stage("f\n");

    let changes = vec![(0, 0, Some("use x;\n".into())), (0, 1, None)];
    assert!(insert_with(&mut stage, changes, 1, "f(${1:a})"));

    assert_eq!(text(&stage), "use x;\nf(a)\n");
    assert_eq!(selected(&mut stage), [(9, 10)]);
}

#[test]
fn changes_out_of_order_or_out_of_bounds_are_refused() {
    let mut stage = stage("abc\n");

    assert!(!insert_with(&mut stage, vec![(2, 3, None), (0, 1, None)], 0, "$1"));
    assert!(!insert_with(&mut stage, vec![(0, 99, None)], 0, "$1"));
    assert_eq!(text(&stage), "abc\n");
}

#[test]
fn undoing_the_snippet_ends_its_session() {
    let mut stage = stage("f\n");
    insert_at(&mut stage, 0, 1, "f(${1:a}, ${2:b})");

    on_editor(&mut stage, |editor, ctx| editor.undo(ctx.runtime()));
    stage.settle();

    assert_eq!(text(&stage), "f\n");
    assert!(session_id(&mut stage).is_none());
    assert_eq!(tabstop_marks(&stage), 0);
}

#[test]
fn moving_off_every_tabstop_ends_the_session() {
    let mut stage = stage("\n");
    insert_at(&mut stage, 0, 0, "f(${1:a}, ${2:b}) + 1");
    stage.settle();
    assert!(session_id(&mut stage).is_some(), "still on a tabstop");

    on_editor(&mut stage, |editor, _| editor.set_selection(Selection::point(8)));
    stage.settle();

    assert!(session_id(&mut stage).is_none());
    assert_eq!(tabstop_marks(&stage), 0);
}

#[test]
fn a_snippet_with_only_a_final_cursor_needs_no_session() {
    let mut stage = stage("\n");

    insert_at(&mut stage, 0, 0, "println!($0)");

    assert_eq!(text(&stage), "println!()\n");
    assert_eq!(selected(&mut stage), [(9, 9)]);
    assert!(session_id(&mut stage).is_none());
    assert_eq!(tabstop_marks(&stage), 0);
}

#[test]
fn a_snippet_takes_the_indent_of_its_line() {
    let mut stage = stage("    \n");

    insert_at(&mut stage, 4, 4, "if $1 {\n\t$0\n}");

    assert_eq!(text(&stage), "    if  {\n    \t\n    }\n");
}

#[test]
fn the_selected_text_is_what_the_editor_has_selected() {
    let mut stage = stage("abc\n");
    on_editor(&mut stage, |editor, _| editor.set_selection(Selection::single(0, 3)));

    insert_at(&mut stage, 3, 3, " <${TM_SELECTED_TEXT}>");

    assert_eq!(text(&stage), "abc <abc>\n");
}

#[test]
fn backspace_on_an_empty_tabstop_deletes_what_is_before_it() {
    let mut stage = stage("\n");
    insert_at(&mut stage, 0, 0, "f(${1:a}, $2)");

    tab(&mut stage, true);
    stage.input(TextIntent::Backspace);

    assert_eq!(text(&stage), "f(a,)\n");
}

#[test]
fn a_snippet_with_no_editor_focused_to_move_through_lands_at_its_end() {
    let mut stage = stage("\n");
    let snippet = Snippet::parse("f(${1:a})$0;");

    on_editor(&mut stage, |editor, ctx| insert(editor, 0, vec![(0, 0, None)], 0, &snippet, ctx));

    assert_eq!(selected(&mut stage), [(4, 4)]);
    assert!(session_id(&mut stage).is_none());
}
