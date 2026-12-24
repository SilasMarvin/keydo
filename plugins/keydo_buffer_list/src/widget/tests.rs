use std::path::Path;
use std::sync::Arc;

use keydo_core::buffer::BufferId;
use keydo_core::buffer::core::Buffer;
use keydo_core::buffer::store::BufferHandle;
use keydo_core::buffer::store::BufferStore;
use keydo_core::config::EditorConfig;
use keydo_core::syntax::LanguageRegistry;
use keydo_core::test::engine;
use keydo_core::test::engine::NoopDispatchSink;
use keydo_core::test::engine::Stage;
use keydo_core::transaction::Transaction;
use ropey::Rope;

use super::BufferListItem;
use super::CloseRefused;
use super::close;
use super::listed;

fn store() -> Arc<BufferStore> {
    engine::buffer_store()
}

/// A stage whose own shown buffer is never the one a test closes.
fn stage() -> Stage {
    let shown = Buffer::builder().from_rope("shown", Rope::from("text")).build().expect("build");
    Stage::new(engine::env(EditorConfig::default()), shown, Arc::new(NoopDispatchSink))
}

fn memory(buffers: &Arc<BufferStore>, name: &str) -> BufferHandle {
    engine::insert(
        buffers,
        Buffer::builder().from_rope(name, Rope::from("text")).build().expect("build"),
    )
}

fn modify(buffers: &BufferStore, buffer_id: BufferId) {
    let buffer = buffers.get(buffer_id).expect("open");
    let mut buffer = buffer.write();
    let txn = Transaction::change(buffer.rope(), [(0, 0, Some("a".into()))].into_iter());
    let base = buffer.history().mutation_epoch();
    buffer.apply(txn.changes(), base, &LanguageRegistry::default()).expect("edit");
}

#[test]
fn every_buffer_kept_until_closed_is_listed_with_whether_it_is_modified() {
    let buffers = store();
    let root = Path::new("/workspace");
    let file = engine::insert(
        &buffers,
        Buffer::builder().from_file(root.join("src/main.rs")).build().expect("build"),
    );
    let scratch = memory(&buffers, "scratch");
    let _held = engine::insert(
        &buffers,
        Buffer::builder().from_rope("preview", Rope::new()).while_held().build().unwrap(),
    );
    modify(&buffers, scratch.id());

    assert_eq!(
        listed(buffers.values(), root),
        [
            BufferListItem { buffer_id: scratch.id(), name: "scratch".into(), modified: true },
            BufferListItem { buffer_id: file.id(), name: "src/main.rs".into(), modified: false },
        ]
    );
}

#[test]
fn a_modified_buffer_closes_only_when_forced() {
    let mut stage = stage();
    let buffers = Arc::clone(stage.env().buffers());
    let buffer_id = memory(&buffers, "scratch").id();
    modify(&buffers, buffer_id);

    assert_eq!(
        stage.handle(|ctx| close(&mut ctx.global_mut(), buffer_id, false)),
        Err(CloseRefused::Unsaved)
    );
    assert!(buffers.contains(buffer_id));
    assert_eq!(stage.handle(|ctx| close(&mut ctx.global_mut(), buffer_id, true)), Ok(()));
    assert!(!buffers.contains(buffer_id));
}

#[test]
fn a_buffer_something_holds_is_not_closed() {
    let mut stage = stage();
    let buffers = Arc::clone(stage.env().buffers());
    let shown = memory(&buffers, "scratch");

    assert_eq!(
        stage.handle(|ctx| close(&mut ctx.global_mut(), shown.id(), false)),
        Err(CloseRefused::Shown)
    );
    assert!(buffers.contains(shown.id()));
}

#[test]
fn a_closed_buffer_leaves_the_list() {
    let mut stage = stage();
    let buffers = Arc::clone(stage.env().buffers());
    let buffer_id = memory(&buffers, "scratch").id();

    stage.handle(|ctx| close(&mut ctx.global_mut(), buffer_id, false)).expect("closes");

    let listed = listed(buffers.values(), Path::new("/"));
    assert!(listed.iter().all(|item| item.buffer_id != buffer_id));
}
