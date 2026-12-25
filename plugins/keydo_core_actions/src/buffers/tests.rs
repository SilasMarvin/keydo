use std::sync::Arc;

use keydo_core::buffer::core::BufferSource;
use keydo_core::buffer::events::BufferOpened;
use keydo_core::config::EditorConfig;
use keydo_core::test::engine;
use keydo_core::test::engine::NoopDispatchSink;
use keydo_core::test::engine::Recorder;
use keydo_core::test::engine::Stage;
use keydo_jump_list::list::JumpList;
use ropey::Rope;

use super::*;

fn memory(name: &str) -> Buffer {
    Buffer::from_rope_with_source(
        BufferSource::Memory { name: name.into() },
        Rope::from_str("text\n"),
        None,
    )
}

/// Shows `buffer_id` in a stage, returning how many jumps that made.
fn jumps_after_showing(stage: &mut Stage, buffer_id: BufferId) -> usize {
    let params = ClapParams::new(GotoBufferArgs { buffer_id });
    stage
        .handle(|ctx| show_buffer(&mut CoreActionsPlugin, &params, ctx))
        .expect("the buffer shows");
    let extensions = stage.window().read_extensions().expect("unlocked");
    extensions.get::<JumpList>().map_or(0, JumpList::len)
}

fn stage() -> Stage {
    Stage::new(engine::env(EditorConfig::default()), memory("shown"), Arc::new(NoopDispatchSink))
}

#[test]
fn a_new_scratch_buffer_is_empty_and_keeps_the_previous_buffer_open() {
    let events = Arc::new(Recorder::default());
    let mut stage =
        Stage::new(engine::env(EditorConfig::default()), memory("shown"), events.clone());
    let previous = stage.buffer().id();
    stage.handle(|ctx| new_scratch_buffer(&mut CoreActionsPlugin, &(), ctx)).unwrap();

    let id = stage.window().active_buffer_id().unwrap();
    assert_ne!(id, previous);
    assert_eq!(events.take_events::<BufferOpened>(), [id]);
    let scratch = stage.env().buffers().get(id).unwrap();
    assert!(matches!(scratch.read().source(), BufferSource::Memory { .. }));
    assert_eq!(scratch.read().rope().len_chars(), 0);
    assert!(!scratch.read().is_modified());
    assert!(stage.env().buffers().contains(previous));
    let extensions = stage.window().read_extensions().unwrap();
    assert_eq!(extensions.get::<JumpList>().unwrap().len(), 1);
}

#[test]
fn showing_another_buffer_records_a_jump() {
    let mut stage = stage();
    let other = engine::insert(stage.env().buffers(), memory("other"));

    assert_eq!(jumps_after_showing(&mut stage, other.id()), 1);
}

#[test]
fn showing_the_shown_buffer_records_nothing() {
    let mut stage = stage();
    let shown = stage.buffer().id();

    assert_eq!(jumps_after_showing(&mut stage, shown), 0);
}
