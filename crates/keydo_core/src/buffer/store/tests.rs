use std::path::Path;
use std::path::PathBuf;

use ropey::Rope;

use super::*;
use crate::buffer::core::FileLoad;
use crate::config::EditorConfig;
use crate::indent::IndentStyle;
use crate::line_ending::LineEnding;

fn store() -> Arc<BufferStore> {
    Arc::new(BufferStore::new())
}

fn buffer() -> Buffer {
    Buffer::builder().from_rope("test", Rope::new()).build().expect("buffer")
}

fn file(path: &str) -> Buffer {
    Buffer::from_rope_with_source(
        BufferSource::File { path: PathBuf::from(path), load: FileLoad::Complete },
        Rope::new(),
        None,
    )
}

fn path_of(store: &BufferStore, id: BufferId) -> PathBuf {
    let buffer = store.get(id).expect("still open");
    let buffer = buffer.read();
    match &buffer.source {
        BufferSource::File { path, .. } => path.clone(),
        BufferSource::Memory { .. } => panic!("a file buffer"),
    }
}

fn partial(path: &str) -> Buffer {
    Buffer::from_rope_with_source(
        BufferSource::File {
            path: PathBuf::from(path),
            load: FileLoad::Partial { line_range: 0..10, truncated: false },
        },
        Rope::new(),
        None,
    )
}

/// A fresh directory under the system temp dir.
fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("keydo-store-{name}-{}", rand::random::<u64>()));
    std::fs::create_dir_all(&dir).expect("scratch dir");
    dir
}

#[test]
fn a_file_is_found_by_the_buffer_holding_it() {
    let store = store();
    let held = store.insert(file("/work/foo.rs"));
    let _other = store.insert(file("/work/other.rs"));

    assert_eq!(store.holding_file(Path::new("/work/foo.rs")), [held.id()]);
    assert!(store.holding_file(Path::new("/work/missing.rs")).is_empty());
}

#[test]
fn a_partial_load_and_a_scratch_buffer_do_not_hold_a_file() {
    let store = store();
    let _partial = store.insert(partial("/work/foo.rs"));
    let _scratch = store.insert(buffer());

    assert!(store.holding_file(Path::new("/work/foo.rs")).is_empty());
}

#[test]
fn a_file_reached_through_a_link_or_a_dot_is_the_same_file() {
    let dir = scratch("same-file");
    let real = dir.join("foo.rs");
    std::fs::write(&real, "fn main() {}\n").expect("write");
    let link = dir.join("link.rs");
    std::os::unix::fs::symlink(&real, &link).expect("symlink");
    let store = store();
    let held = store.insert(file(real.to_str().expect("utf-8")));

    assert_eq!(store.holding_file(&link), [held.id()], "through a symlink");
    assert_eq!(store.holding_file(&dir.join(".").join("foo.rs")), [held.id()], "through a dot");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn a_closed_buffer_no_longer_holds_its_file() {
    let store = store();
    let id = store.insert(file("/work/foo.rs")).id();

    store.remove(id).expect("removed");

    assert!(store.holding_file(Path::new("/work/foo.rs")).is_empty());
}

#[test]
fn a_moved_file_takes_the_named_buffers_along_and_leaves_the_rest() {
    let store = store();
    let one = store.insert(file("/work/foo.rs"));
    let two = store.insert(file("/work/foo.rs"));
    let elsewhere = store.insert(file("/work/other.rs"));

    let to = PathBuf::from("/work/bar.rs");
    let moved = store.retarget(&[(one.id(), to.clone()), (two.id(), to)]);

    let ids: Vec<BufferId> = moved.iter().map(|(retarget, _)| retarget.buffer_id).collect();
    assert_eq!(ids, [one.id(), two.id()]);
    assert_eq!(path_of(&store, one.id()), Path::new("/work/bar.rs"));
    assert_eq!(path_of(&store, two.id()), Path::new("/work/bar.rs"));
    assert_eq!(path_of(&store, elsewhere.id()), Path::new("/work/other.rs"));
}

#[cfg(unix)]
#[test]
fn a_file_not_on_disk_yet_resolves_through_its_directory() {
    let dir = tempfile::tempdir().expect("tempdir");
    let real = dir.path().join("real");
    std::fs::create_dir(&real).expect("real");
    let link = dir.path().join("link");
    std::os::unix::fs::symlink(&real, &link).expect("link");

    assert_eq!(canonical(&link.join("new.rs")), canonical(&real).join("new.rs"));
    let dangling = dir.path().join("alias.rs");
    std::os::unix::fs::symlink("link/new.rs", &dangling).unwrap();
    assert_eq!(canonical(&dangling), canonical(&real.join("new.rs")));
    assert_eq!(canonical(Path::new("/no/such/dir/x.rs")), Path::new("/no/such/dir/x.rs"));
}

#[test]
fn the_generation_moves_when_a_buffer_opens_closes_or_moves() {
    let store = store();
    let mut seen = store.generation();
    let mut moved = || {
        let now = store.generation();
        std::mem::replace(&mut seen, now) != now
    };

    let kept = store.insert(file("/work/foo.rs"));
    assert!(moved(), "opened");
    store.retarget(&[(kept.id(), PathBuf::from("/work/bar.rs"))]);
    assert!(moved(), "moved");
    let held = Buffer::builder().while_held().from_rope("held", Rope::new()).build();
    let held = store.insert(held.expect("buffer"));
    assert!(moved(), "opened while held");
    drop(held);
    assert!(moved(), "closed with its last handle");
    let id = kept.id();
    drop(kept);
    assert!(!moved(), "a kept buffer stays open without a handle");
    store.remove(id).expect("removed");
    assert!(moved(), "removed");
}

#[test]
fn returning_to_the_same_path_invalidates_old_results_but_does_not_edit_text() {
    let store = store();
    let kept = store.insert(file("/work/foo.rs"));
    let buffer = store.get_from_handle(&kept);
    let epoch = buffer.read().history().mutation_epoch();
    assert_eq!(buffer.read().source_generation(), 0);
    store.retarget(&[(kept.id(), PathBuf::from("/work/bar.rs"))]);
    store.retarget(&[(kept.id(), PathBuf::from("/work/foo.rs"))]);
    assert_eq!(buffer.read().source_generation(), 2);
    assert_eq!(buffer.read().history().mutation_epoch(), epoch);
    assert!(store.take_retargeted().is_empty());
}

#[test]
fn a_moved_buffer_is_announced_once() {
    let store = store();
    let handle = store.insert(file("/work/foo.rs"));

    store.retarget(&[(handle.id(), PathBuf::from("/work/bar.rs"))]);
    store.retarget(&[(handle.id(), PathBuf::from("/work/baz.rs"))]);

    let moved = Retarget {
        buffer_id: handle.id(),
        from: Some(PathBuf::from("/work/foo.rs")),
        to: PathBuf::from("/work/baz.rs"),
    };
    assert_eq!(store.take_retargeted(), [moved]);
    assert!(store.take_retargeted().is_empty());
}

#[test]
fn a_move_undone_or_closed_before_it_is_taken_is_not_announced() {
    let store = store();
    let back = store.insert(file("/work/foo.rs"));
    let closed = store.insert(file("/work/other.rs")).id();

    store.retarget(&[(back.id(), PathBuf::from("/work/bar.rs")), (closed, "/work/x.rs".into())]);
    store.retarget(&[(back.id(), PathBuf::from("/work/foo.rs"))]);
    store.remove(closed).expect("removed");

    assert!(store.take_retargeted().is_empty());
}

#[test]
fn the_buffers_under_a_directory_are_every_file_inside_it() {
    let store = store();
    let inside = store.insert(file("/work/src/foo.rs"));
    let deeper = store.insert(file("/work/src/nested/bar.rs"));
    let _beside = store.insert(file("/work/srcs/baz.rs"));
    let _scratch = store.insert(buffer());

    let mut under = store.under(Path::new("/work/src"));
    under.sort_unstable_by(|(_, a), (_, b)| a.cmp(b));

    assert_eq!(
        under,
        [(inside.id(), PathBuf::from("foo.rs")), (deeper.id(), "nested/bar.rs".into())]
    );
    assert_eq!(store.under(Path::new("/work/src/foo.rs")), [(inside.id(), PathBuf::new())]);
}

#[test]
fn a_moved_buffer_indents_by_the_editorconfig_where_it_went() {
    let dir = scratch("editorconfig");
    for (sub, style, ending) in [("tabs", "tab", "lf"), ("spaces", "space", "crlf")] {
        std::fs::create_dir_all(dir.join(sub)).expect("dir");
        let config = format!("root = true\n[*]\nindent_style = {style}\nend_of_line = {ending}\n");
        std::fs::write(dir.join(sub).join(".editorconfig"), config).expect("write");
    }
    let store = store();
    let from = dir.join("tabs").join("x.rs");
    std::fs::write(&from, "").expect("write");
    let handle = store.insert(Buffer::builder().from_file(from).build().expect("builds"));
    let style = || {
        let buffer = store.get(handle.id()).expect("still open");
        buffer.read().indentation(&EditorConfig::default()).style()
    };
    assert_eq!(style(), IndentStyle::Tabs);

    store.retarget(&[(handle.id(), dir.join("spaces").join("x.rs"))]);

    assert!(matches!(style(), IndentStyle::Spaces(_)));
    let line_ending = store.get(handle.id()).expect("still open").read().line_ending();
    assert_eq!(line_ending, LineEnding::Crlf);
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn a_moved_buffer_comes_back_readable() {
    let store = store();
    let handle = store.insert(file("/work/foo.rs"));

    let moved = store.retarget(&[(handle.id(), PathBuf::from("/work/bar.rs"))]);

    let (_, buffer) = moved.first().expect("it moved");
    assert!(!buffer.is_locked(), "handed back unlocked");
}

#[test]
fn a_scratch_buffer_and_a_closed_one_have_no_file_to_move() {
    let store = store();
    let scratch = store.insert(buffer());
    let gone = store.insert(file("/work/foo.rs")).id();
    store.remove(gone).expect("removed");

    let to = PathBuf::from("/work/bar.rs");
    assert!(store.retarget(&[(scratch.id(), to.clone()), (gone, to)]).is_empty());
    assert!(store.take_retargeted().is_empty(), "nothing moved, so nothing to announce");
}

#[test]
fn a_buffer_stays_open_when_its_last_handle_drops() {
    let store = store();
    let handle = store.insert(buffer());
    let id = handle.id();

    drop(handle.clone());
    drop(handle);

    assert!(store.contains(id), "kept until removed");
    assert!(store.take_closed().is_empty());
}

#[test]
fn a_buffer_built_while_held_closes_with_its_last_handle() {
    let store = store();
    let held = Buffer::builder().while_held().from_rope("preview", Rope::new()).build();
    let handle = store.insert(held.expect("buffer"));
    let id = handle.id();
    let second = handle.clone();

    drop(handle);
    assert!(store.take_closed().is_empty(), "one of two holders let go");

    drop(second);
    assert!(!store.contains(id));
    assert_eq!(store.take_closed(), [id]);
}

#[test]
fn draining_twice_reports_a_close_once() {
    let store = store();
    let id = store.insert(buffer()).id();
    store.remove(id).expect("removed");

    assert_eq!(store.take_closed(), [id]);
    assert!(store.take_closed().is_empty());
}

#[test]
fn a_held_buffer_cannot_be_removed() {
    let store = store();
    let handle = store.insert(buffer());
    let id = handle.id();

    assert_eq!(store.remove(id), Err(RemoveBufferError::InUse { buffer_id: id, handles: 1 }));
    assert!(store.contains(id));
    assert!(store.take_closed().is_empty());
}

#[test]
fn removing_a_buffer_closes_it_exactly_once() {
    let store = store();
    let id = store.insert(buffer()).id();

    assert_eq!(store.remove(id), Ok(()));
    assert_eq!(store.remove(id), Err(RemoveBufferError::NotOpen { buffer_id: id }));

    assert_eq!(store.take_closed(), [id]);
}

#[test]
fn a_removed_buffer_cannot_be_leased() {
    let store = store();
    let id = store.insert(buffer()).id();
    store.remove(id).expect("removed");

    assert!(store.lease(id).is_none());
}
