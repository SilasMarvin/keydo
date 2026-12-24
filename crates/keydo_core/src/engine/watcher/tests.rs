use std::fs;

use tokio::sync::mpsc;

use super::*;
use crate::buffer::core::Buffer;

#[test]
fn only_a_change_to_an_open_file_is_looked_at() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (open, other) = (dir.path().join("open.txt"), dir.path().join("other.txt"));
    fs::write(&open, "one\n").expect("write");
    let buffers = Arc::new(BufferStore::new());
    let buffer = Buffer::builder().from_file(open.clone()).build().expect("buffer");
    let handle = buffers.insert(buffer);
    fs::write(&open, "twenty\n").expect("change it on disk");
    fs::write(&other, "other\n").expect("write other");
    let (engine, mut sent) = mpsc::unbounded_channel();
    let files = Watched::default();
    files.write().insert(canonical(&open), vec![handle.id()]);
    let checker = Checker { buffers, files, engine };

    checker.answer(
        [Look::Files(vec![canonical(&other)]), Look::Files(vec![canonical(&open)])].into_iter(),
    );

    let looked: Vec<BufferId> = iter::from_fn(|| sent.try_recv().ok())
        .map(|msg| match msg {
            EngineMsg::Disk { buffer_id, .. } => buffer_id,
            _ => panic!("only disk changes are sent"),
        })
        .collect();
    assert_eq!(looked, [handle.id()]);
}
