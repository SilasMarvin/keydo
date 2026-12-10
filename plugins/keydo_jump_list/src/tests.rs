use std::path::Path;
use std::sync::Arc;

use keydo_core::Tendril;
use keydo_core::action::ParsedActionParams;
use keydo_core::buffer::BufferId;
use keydo_core::buffer::core::Buffer;
use keydo_core::buffer::core::BufferSource;
use keydo_core::buffer::store::BufferHandle;
use keydo_core::config::EditorConfig;
use keydo_core::context::CtxMut;
use keydo_core::context::Global;
use keydo_core::movement::Movement;
use keydo_core::selection::Range;
use keydo_core::selection::Selection;
use keydo_core::test::runtime;
use keydo_core::test::runtime::NoopDispatchSink;
use keydo_core::test::runtime::Stage;
use keydo_core::transaction::Transaction;
use keydo_core::tui::widget::editor::Editor;
use ropey::Rope;
use smallvec::smallvec;

use crate::JumpListPlugin;
use crate::Jumps;
use crate::Location;
use crate::forget_window;
use crate::list::CAPACITY;
use crate::list::JumpId;
use crate::list::JumpList;
use crate::picker::GoToJumpArgs;
use crate::picker::items;

fn memory(name: &str, text: &str) -> Buffer {
    Buffer::from_rope_with_source(
        BufferSource::Memory { name: name.into() },
        Rope::from_str(text),
        None,
    )
}

fn stage(text: &str) -> Stage {
    Stage::new(
        runtime::env(EditorConfig::default()),
        memory("shown", text),
        Arc::new(NoopDispatchSink),
    )
}

fn open(stage: &Stage, text: &str) -> BufferHandle {
    stage.env().buffers().insert(memory("other", text))
}

fn at(buffer: BufferId, pos: usize) -> Location {
    Location { buffer, selection: Selection::point(pos) }
}

fn push(stage: &mut Stage, from: Location) {
    stage.handle(|ctx| crate::push(ctx, from));
}

fn back(stage: &mut Stage, here: Location, count: usize) -> Option<Location> {
    stage.handle(|ctx| crate::backward(ctx, here, count))
}

fn forward(stage: &mut Stage, count: usize) -> Option<Location> {
    stage.handle(|ctx| crate::forward(ctx, count))
}

fn list<R>(stage: &Stage, read: impl FnOnce(&JumpList) -> R) -> R {
    read(
        stage.window().read_extensions().expect("unlocked").get::<JumpList>().expect("a jump list"),
    )
}

fn id_at(stage: &Stage, index: usize) -> JumpId {
    list(stage, |list| list.get(index).expect("a jump there").id())
}

fn go_to(stage: &mut Stage, here: Location, id: JumpId) -> Option<Location> {
    stage.handle(|ctx| crate::go_to(ctx, here, id))
}

fn selection(stage: &mut Stage) -> Selection {
    stage.act(|editor: &mut Editor, _| editor.document.selection().clone())
}

fn insert(stage: &Stage, buffer: BufferId, pos: usize, text: &str) {
    let buffer = stage.env().buffers().get(buffer).expect("an open buffer");
    let mut guard = buffer.write();
    let changes =
        Transaction::change(&guard.rope, [(pos, pos, Some(Tendril::from(text)))].into_iter())
            .changes()
            .clone();
    let epoch = guard.history.mutation_epoch();
    guard
        .apply(&changes, epoch, stage.env().live_config().load().runtime.syntax_loader())
        .expect("the edit fits");
}

fn jump_marks(stage: &Stage, buffer: BufferId) -> usize {
    let buffer = stage.env().buffers().get(buffer).expect("an open buffer");
    buffer.read().marks.get::<Jumps>().map_or(0, |tree| tree.len())
}

#[test]
fn going_back_lands_where_the_window_jumped_from() {
    let mut stage = stage("one\ntwo\nthree\n");
    let shown = stage.buffer().id();
    push(&mut stage, at(shown, 4));

    assert_eq!(back(&mut stage, at(shown, 10), 1), Some(at(shown, 4)));
}

#[test]
fn going_forward_returns_to_where_going_back_started() {
    let mut stage = stage("one\ntwo\nthree\n");
    let shown = stage.buffer().id();
    push(&mut stage, at(shown, 4));
    back(&mut stage, at(shown, 10), 1);

    assert_eq!(forward(&mut stage, 1), Some(at(shown, 10)));
    assert_eq!(forward(&mut stage, 1), None);
}

#[test]
fn a_jump_follows_edits_made_before_it() {
    let mut stage = stage("one\ntwo\nthree\n");
    let shown = stage.buffer().id();
    push(&mut stage, at(shown, 4));

    insert(&stage, shown, 0, "zero\n");

    assert_eq!(back(&mut stage, at(shown, 0), 1), Some(at(shown, 9)));
}

#[test]
fn a_jump_keeps_every_range_and_its_direction() {
    let mut stage = stage("one two three\n");
    let shown = stage.buffer().id();
    let selection = Selection::new(smallvec![Range::new(3, 0), Range::new(4, 7)], 1);
    push(&mut stage, Location { buffer: shown, selection: selection.clone() });

    let to = back(&mut stage, at(shown, 10), 1).expect("a jump");

    let at_selection = Location { buffer: shown, selection };
    assert!(stage.read_only(|ctx| to.same_place(&at_selection, ctx.buffers())));
}

#[test]
fn pushing_where_the_newest_jump_is_adds_nothing() {
    let mut stage = stage("one\ntwo\nthree\n");
    let shown = stage.buffer().id();
    push(&mut stage, at(shown, 4));
    push(&mut stage, at(shown, 4));

    assert_eq!(list(&stage, JumpList::len), 1);
    assert_eq!(jump_marks(&stage, shown), 1);
}

#[test]
fn going_back_from_a_saved_selection_skips_past_it() {
    let mut stage = stage("one\ntwo\nthree\n");
    let shown = stage.buffer().id();
    push(&mut stage, at(shown, 4));
    push(&mut stage, at(shown, 10));

    assert_eq!(back(&mut stage, at(shown, 10), 1), Some(at(shown, 4)));
}

#[test]
fn a_new_jump_forgets_the_ones_ahead() {
    let mut stage = stage("one\ntwo\nthree\nfour\n");
    let shown = stage.buffer().id();
    push(&mut stage, at(shown, 0));
    push(&mut stage, at(shown, 4));
    back(&mut stage, at(shown, 8), 2);

    push(&mut stage, at(shown, 14));

    let kept: Vec<_> = stage.read_only(|ctx| {
        list(&stage, |list| list.jumps().map(|jump| jump.resolve(ctx.buffers())).collect())
    });
    assert_eq!(kept, [Some(at(shown, 14))], "the jump the window stood at goes too");
    assert_eq!(jump_marks(&stage, shown), 1, "forgotten jumps release their marks");
}

#[test]
fn going_back_further_than_the_list_reaches_does_nothing() {
    let mut stage = stage("one\ntwo\n");
    let shown = stage.buffer().id();
    push(&mut stage, at(shown, 4));

    assert_eq!(back(&mut stage, at(shown, 0), 2), None);
    assert_eq!(list(&stage, |list| (list.len(), list.current())), (1, 1));
}

#[test]
fn a_full_list_forgets_its_oldest_jump_and_its_marks() {
    let mut stage = stage(&"x\n".repeat(CAPACITY + 1));
    let shown = stage.buffer().id();
    for line in 0..=CAPACITY {
        push(&mut stage, at(shown, line * 2));
    }

    assert_eq!(list(&stage, JumpList::len), CAPACITY);
    assert_eq!(jump_marks(&stage, shown), CAPACITY);
    let oldest = stage.read_only(|ctx| {
        list(&stage, |list| list.get(0).and_then(|jump| jump.resolve(ctx.buffers())))
    });
    assert_eq!(oldest, Some(at(shown, 2)));
}

#[test]
fn going_back_reaches_another_buffer() {
    let mut stage = stage("one\n");
    let shown = stage.buffer().id();
    let other = open(&stage, "elsewhere\n");
    push(&mut stage, at(other.id(), 5));

    assert_eq!(back(&mut stage, at(shown, 0), 1), Some(at(other.id(), 5)));
}

#[test]
fn jumps_into_a_closed_buffer_are_forgotten() {
    let mut stage = stage("one\ntwo\n");
    let shown = stage.buffer().id();
    let other = open(&stage, "elsewhere\n");
    let closed = other.id();
    push(&mut stage, at(shown, 4));
    push(&mut stage, at(closed, 5));

    drop(other);
    stage.env().buffers().remove(closed).expect("nothing holds the buffer");

    assert_eq!(back(&mut stage, at(shown, 0), 1), Some(at(shown, 4)));
    assert_eq!(list(&stage, JumpList::len), 2, "the place going back started is kept");
}

#[test]
fn a_closed_window_leaves_no_marks_behind() {
    let mut stage = stage("one\ntwo\n");
    let shown = stage.buffer().id();
    push(&mut stage, at(shown, 4));
    let window = stage.window().id;

    stage
        .handle_windowless(|ctx: &mut CtxMut<'_, Global>| {
            forget_window(&mut JumpListPlugin, &window, ctx)
        })
        .expect("forgotten");

    assert_eq!(jump_marks(&stage, shown), 0);
}

#[test]
fn a_count_goes_back_that_many_jumps() {
    let mut stage = stage("one\ntwo\nthree\nfour\n");
    let shown = stage.buffer().id();
    for pos in [0, 4, 8] {
        push(&mut stage, at(shown, pos));
    }

    assert_eq!(back(&mut stage, at(shown, 14), 2), Some(at(shown, 4)));
}

#[test]
fn going_back_from_a_full_list_counts_past_the_jump_it_forgot() {
    let mut stage = stage(&"x\n".repeat(CAPACITY + 1));
    let shown = stage.buffer().id();
    for line in 0..CAPACITY {
        push(&mut stage, at(shown, line * 2));
    }

    let newest = (CAPACITY - 1) * 2;
    assert_eq!(back(&mut stage, at(shown, CAPACITY * 2), 1), Some(at(shown, newest)));
    assert_eq!(list(&stage, JumpList::len), CAPACITY);
}

#[test]
fn a_locked_list_records_nothing_and_leaves_no_marks() {
    let mut stage = stage("one\ntwo\n");
    let shown = stage.buffer().id();
    push(&mut stage, at(shown, 0));

    stage.handle(|ctx| {
        let _held = ctx.read_only().read_extensions();
        crate::record(ctx, at(shown, 4));
    });

    assert_eq!(list(&stage, JumpList::len), 1);
    assert_eq!(jump_marks(&stage, shown), 1);
}

#[test]
fn a_move_that_lands_elsewhere_records_where_it_left() {
    let mut stage = stage("one\ntwo\nthree\n");
    let shown = stage.buffer().id();

    stage.act(|editor: &mut Editor, ctx| {
        crate::jump(&mut ctx.in_window_mut(), editor, |editor| {
            editor.goto_last_line(Movement::Move)
        });
    });

    assert_eq!(list(&stage, |list| list.len()), 1);
    assert_eq!(back(&mut stage, at(shown, 8), 1), Some(at(shown, 0)));
}

#[test]
fn a_move_that_stays_put_records_nothing() {
    let mut stage = stage("one\ntwo\nthree\n");

    stage.act(|editor: &mut Editor, ctx| {
        crate::jump(&mut ctx.in_window_mut(), editor, |editor| {
            editor.goto_file_start(Movement::Move)
        });
    });

    assert!(stage.window().read_extensions().expect("unlocked").get::<JumpList>().is_none());
}

#[test]
fn a_point_is_the_same_place_as_the_character_it_covers() {
    let stage = stage("one\ntwo\n");
    let shown = stage.buffer().id();
    let block = Location { buffer: shown, selection: Selection::single(0, 1) };

    stage.read_only(|ctx| {
        assert!(at(shown, 0).same_place(&block, ctx.buffers()));
        assert!(!at(shown, 1).same_place(&block, ctx.buffers()));
    });
}

#[test]
fn a_goto_onto_the_character_under_the_cursor_records_nothing() {
    let mut stage = stage("one\ntwo\nthree\n");

    stage.act(|editor: &mut Editor, ctx| {
        editor.set_selection(Selection::single(0, 1));
        crate::jump(&mut ctx.in_window_mut(), editor, |editor| {
            editor.goto_file_start(Movement::Move)
        });
    });

    assert!(stage.window().read_extensions().expect("unlocked").get::<JumpList>().is_none());
}

#[test]
fn going_to_a_jump_from_past_the_newest_records_here_to_come_back_to() {
    let mut stage = stage("one\ntwo\nthree\n");
    let shown = stage.buffer().id();
    push(&mut stage, at(shown, 4));
    push(&mut stage, at(shown, 10));
    let oldest = id_at(&stage, 0);

    assert_eq!(go_to(&mut stage, at(shown, 12), oldest), Some(at(shown, 4)));
    assert_eq!(list(&stage, |list| (list.len(), list.current())), (3, 0));
    assert_eq!(forward(&mut stage, 2), Some(at(shown, 12)));
}

#[test]
fn going_to_a_jump_mid_list_moves_there_without_recording() {
    let mut stage = stage("one\ntwo\nthree\n");
    let shown = stage.buffer().id();
    push(&mut stage, at(shown, 4));
    push(&mut stage, at(shown, 10));
    back(&mut stage, at(shown, 12), 2);
    let newest = id_at(&stage, 2);

    assert_eq!(go_to(&mut stage, at(shown, 4), newest), Some(at(shown, 12)));
    assert_eq!(list(&stage, |list| (list.len(), list.current())), (3, 2));
    assert_eq!(back(&mut stage, at(shown, 12), 1), Some(at(shown, 10)));
}

#[test]
fn going_to_a_jump_no_longer_listed_does_nothing() {
    let mut stage = stage("one\ntwo\n");
    let shown = stage.buffer().id();
    push(&mut stage, at(shown, 4));

    assert_eq!(go_to(&mut stage, at(shown, 0), "99".parse().expect("an id")), None);
    assert_eq!(list(&stage, |list| (list.len(), list.current())), (1, 1));
}

#[test]
fn the_picker_lists_jumps_newest_first_marking_where_the_window_is() {
    let mut stage = stage("one\n  two\nthree\n");
    let shown = stage.buffer().id();
    push(&mut stage, at(shown, 0));
    push(&mut stage, at(shown, 6));
    back(&mut stage, at(shown, 10), 1);

    let (jumps, current) =
        list(&stage, |list| (list.jumps().cloned().collect::<Vec<_>>(), list.current()));
    let listed = stage.read_only(|ctx| items(&jumps, current, ctx.buffers(), Path::new("/")));
    let rows: Vec<_> = listed
        .iter()
        .map(|item| {
            (item.location.clone(), item.current, item.name.as_str(), item.line, item.column)
        })
        .collect();

    assert_eq!(
        rows,
        [
            (at(shown, 10), false, "shown", 3, 1),
            (at(shown, 6), true, "shown", 2, 3),
            (at(shown, 0), false, "shown", 1, 1),
        ]
    );
    assert_eq!(listed[1].text, "two");
}

#[test]
fn picking_a_jump_in_the_shown_buffer_moves_the_editor_there() {
    let mut stage = stage("one\ntwo\nthree\n");
    let shown = stage.buffer().id();
    push(&mut stage, at(shown, 4));
    let params = ParsedActionParams::new(GoToJumpArgs { jump: id_at(&stage, 0) });

    stage.handle(|ctx| JumpListPlugin.go_to_jump(&params, ctx)).expect("the jump goes");

    assert_eq!(selection(&mut stage), Selection::point(4));
}

#[test]
fn picking_a_jump_in_another_buffer_shows_it() {
    let mut stage = stage("one\ntwo\n");
    let other = open(&stage, "alpha\nbeta\n").id();
    push(&mut stage, at(other, 6));
    let params = ParsedActionParams::new(GoToJumpArgs { jump: id_at(&stage, 0) });

    stage.handle(|ctx| JumpListPlugin.go_to_jump(&params, ctx)).expect("the jump goes");

    assert_eq!(stage.window().active_buffer_id, Some(other));
    assert_eq!(selection(&mut stage), Selection::point(6));
}
