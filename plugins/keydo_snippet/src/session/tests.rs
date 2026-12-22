use std::sync::Arc;

use keydo_core::buffer::core::BufferSource;
use keydo_core::config::EditorConfig;
use keydo_core::context::Ctx;
use keydo_core::input::TextIntent;
use keydo_core::mode::Mode;
use keydo_core::plugin::deps::ratatui;
use keydo_core::plugin::deps::ratatui::layout::Rect;
use keydo_core::register_mode;
use keydo_core::test::runtime;
use keydo_core::test::runtime::NoopDispatchSink;
use keydo_core::test::runtime::Stage;
use keydo_core::tui::widget::Floatable;
use keydo_core::tui::widget::Focus;
use keydo_core::tui::widget::Focusable;
use keydo_core::tui::widget::Renderable;
use keydo_core::window::handle::Handle;

use super::*;

struct Elsewhere;

impl Mode for Elsewhere {
    const ID: &'static str = "test.snippet.elsewhere";
    const TITLE: &'static str = "Elsewhere";
    const DESCRIPTION: &'static str = "An editor mode other than the one a snippet goes in in.";
    type Widget = Editor;
}

register_mode!(Elsewhere);

/// A floating widget that takes focus from the editor.
struct Aside;

impl Renderable for Aside {
    type Mount = Focus;

    fn render(&self, _: Rect, _: &mut ratatui::buffer::Buffer, _: Ctx<'_, Of<Self>>) {}
}

impl Focusable for Aside {}

impl Floatable for Aside {
    fn place(&self, _: Ctx<'_, Of<Self>>) -> Option<Rect> {
        None
    }
}

struct AsideMode;

impl Mode for AsideMode {
    const ID: &'static str = "test.snippet.aside";
    const TITLE: &'static str = "Aside";
    const DESCRIPTION: &'static str = "A widget focused instead of the editor.";
    type Widget = Aside;
}

register_mode!(AsideMode);

fn stage(text: &str) -> Stage {
    let buffer = Buffer::from_rope_with_source(
        BufferSource::Memory { name: "snippet".into() },
        Rope::from_str(text),
        None,
    );
    Stage::new(runtime::env(EditorConfig::default()), buffer, Arc::new(NoopDispatchSink))
}

fn editor(stage: &Stage) -> Handle<Editor> {
    stage.main::<Editor>()
}

/// Runs `run` on the stage's editor, as an action on it runs.
fn on_editor<R>(
    stage: &mut Stage,
    run: impl FnOnce(&mut Editor, &mut CtxMut<'_, Of<Editor>>) -> R,
) -> R {
    let editor = editor(stage);
    stage.act_on(editor, run)
}

/// Applies `changes` through the stage's editor, the one at `at` inserting `snippet`.
fn insert_with(stage: &mut Stage, changes: Vec<Change>, at: usize, snippet: &str) -> bool {
    let snippet = Snippet::parse(snippet);
    on_editor(stage, |editor, ctx| insert(editor, changes, at, &snippet, Indenting::Adjusted, ctx))
}

fn insert_at(stage: &mut Stage, start: usize, end: usize, snippet: &str) {
    assert!(insert_with(stage, vec![(start, end, None)], 0, snippet));
}

fn text(stage: &Stage) -> String {
    stage.env().buffers().get_from_handle(stage.buffer()).read().rope().to_string()
}

/// The editor's selection, as `(anchor, head)` pairs.
fn selected(stage: &mut Stage) -> Vec<(usize, usize)> {
    on_editor(stage, |editor, _| {
        editor.document().selection().iter().map(|range| (range.anchor, range.head)).collect()
    })
}

/// Whether a session is attached to the stage's editor.
fn in_session(stage: &mut Stage) -> bool {
    let editor = editor(stage);
    stage.read_only(|ctx| ctx.attached::<SnippetSession>(editor).next().is_some())
}

fn tab(stage: &mut Stage, forward: bool) {
    let editor = editor(stage);
    let acted = stage.act_attached(editor, |session: &mut SnippetSession, editor, ctx| {
        let moved =
            if forward { session.next(editor, &(), ctx) } else { session.prev(editor, &(), ctx) };
        moved.expect("a tabstop to go to")
    });
    assert!(acted, "a session");
}

fn tabstop_marks(stage: &Stage) -> usize {
    let buffer = stage.env().buffers().get_from_handle(stage.buffer());
    let buffer = buffer.read();
    buffer.marks().get::<Tabstops>().map_or(0, |tree| tree.len())
}

#[test]
fn a_snippet_goes_in_with_its_first_tabstop_selected_and_a_session_over_it() {
    let mut stage = stage("x\n");

    insert_at(&mut stage, 1, 1, "compute(${1:first}, ${2:second})$0");

    assert_eq!(text(&stage), "xcompute(first, second)\n");
    assert_eq!(selected(&mut stage), [(9, 14)]);
    assert!(in_session(&mut stage));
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
    assert!(!in_session(&mut stage), "the final cursor ends it");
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
    assert!(in_session(&mut stage), "still on its tabstop");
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
    let buffer = stage.env().buffers().get_from_handle(stage.buffer());
    {
        let mut buffer = buffer.write();
        let change = Transaction::change(buffer.rope(), [(0, 0, Some("// \n".into()))].into_iter());
        let epoch = buffer.history().mutation_epoch();
        let configured = stage.env().live_config().load();
        let loader = configured.runtime.languages();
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
    assert!(!in_session(&mut stage));
    assert_eq!(tabstop_marks(&stage), 0);
}

#[test]
fn leaving_the_mode_it_went_in_in_ends_the_session() {
    let mut stage = stage("\n");
    insert_at(&mut stage, 0, 0, "f(${1:a}, ${2:b})");
    assert!(in_session(&mut stage), "on its first tabstop");

    let editor = editor(&stage);
    stage.handle(|ctx| ctx.set_mode::<Elsewhere>(editor));

    assert!(!in_session(&mut stage));
    assert_eq!(tabstop_marks(&stage), 0);
}

#[test]
fn moving_off_every_tabstop_ends_the_session() {
    let mut stage = stage("\n");
    insert_at(&mut stage, 0, 0, "f(${1:a}, ${2:b}) + 1");
    stage.settle();
    assert!(in_session(&mut stage), "still on a tabstop");

    on_editor(&mut stage, |editor, _| editor.set_selection(Selection::point(8)));
    stage.settle();

    assert!(!in_session(&mut stage));
    assert_eq!(tabstop_marks(&stage), 0);
}

#[test]
fn a_snippet_with_only_a_final_cursor_needs_no_session() {
    let mut stage = stage("\n");

    insert_at(&mut stage, 0, 0, "println!($0)");

    assert_eq!(text(&stage), "println!()\n");
    assert_eq!(selected(&mut stage), [(9, 9)]);
    assert!(!in_session(&mut stage));
    assert_eq!(tabstop_marks(&stage), 0);
}

#[test]
fn a_snippet_takes_the_indent_of_its_line() {
    let mut stage = stage("    \n");

    insert_at(&mut stage, 4, 4, "if $1 {\n\t$0\n}");

    assert_eq!(text(&stage), "    if  {\n        \n    }\n");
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

    stage.handle(|ctx| {
        let elsewhere = ctx.add_floating_focus::<AsideMode>(Aside, 1);
        ctx.set_focus(elsewhere);
    });

    on_editor(&mut stage, |editor, ctx| {
        insert(editor, vec![(0, 0, None)], 0, &snippet, Indenting::Adjusted, ctx)
    });

    assert_eq!(selected(&mut stage), [(4, 4)]);
    assert!(!in_session(&mut stage));
}
