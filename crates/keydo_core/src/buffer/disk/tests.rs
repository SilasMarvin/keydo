use std::os::unix::fs::symlink;
use std::path::Path;
use std::path::PathBuf;
use std::time::Duration;

use keydo_stdx::range::Range as MarkRange;

use super::*;
use crate::buffer::shared::SharedBuffer;
use crate::mark::MarkNamespace;
use crate::selection::Selection;
use crate::syntax::LanguageRegistry;
use crate::transaction::Transaction;

/// Writes `text` to `path` and dates it `seconds` past the epoch, past any clock granularity.
fn write(path: &Path, text: &str, seconds: u64) {
    fs::write(path, text).expect("write");
    let file = fs::File::options().write(true).open(path).expect("open");
    file.set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(seconds)).expect("date");
}

fn opened(text: &str) -> (SharedBuffer, PathBuf, tempfile::TempDir) {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("watched.txt");
    write(&path, text, 1_000);
    let buffer = Buffer::builder().from_file(path.clone()).build().expect("load");
    (SharedBuffer::new(buffer), path, dir)
}

fn check(buffer: &SharedBuffer) -> Option<DiskChange> {
    check_disk(buffer).expect("checked").map(|check| check.change)
}

/// Checks the file and reloads what changed, as the editor does, returning whether it did.
fn follow(buffer: &SharedBuffer) -> bool {
    let Some(DiskChange::Changed(reload)) = check(buffer) else { return false };
    buffer.write().reload(reload, &LanguageRegistry::default()).expect("reloaded")
}

fn type_into(buffer: &SharedBuffer, text: &str) {
    let mut guard = buffer.write();
    let txn = Transaction::change(&guard.rope, [(0, 0, Some(text.into()))].into_iter());
    let base = guard.history.mutation_epoch();
    guard.apply(txn.changes(), base, &LanguageRegistry::default()).expect("edit");
}

fn text(buffer: &SharedBuffer) -> String {
    buffer.read().rope.to_string()
}

#[test]
fn a_dangling_chain_resolves_each_link_from_its_own_directory() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let nested = root.join("nested");
    fs::create_dir(&nested).unwrap();
    symlink("nested/next", root.join("first")).unwrap();
    symlink("../last", nested.join("next")).unwrap();
    symlink(nested.join("new.txt"), root.join("last")).unwrap();

    let expected = nested.canonicalize().unwrap().join("new.txt");
    assert_eq!(destination(&root.join("first")).unwrap(), expected);
    assert!(!expected.exists());
    fs::write(&expected, "saved").unwrap();
    assert_eq!(destination(&root.join("first")).unwrap(), expected);
}

#[test]
fn a_link_cycle_and_a_missing_directory_are_not_new_files() {
    let dir = tempfile::tempdir().unwrap();
    let first = dir.path().join("first");
    let next = dir.path().join("next");
    symlink("next", &first).unwrap();
    symlink("first", &next).unwrap();
    assert!(destination(&first).is_err());

    fs::remove_file(&next).unwrap();
    symlink("missing/.", &next).unwrap();
    assert!(destination(&first).is_err());
}

#[test]
fn a_file_as_it_was_loaded_is_left_alone() {
    let (buffer, _path, _dir) = opened("one\n");

    assert!(check(&buffer).is_none());
}

#[test]
fn a_file_changed_on_disk_is_reloaded_once() {
    let (buffer, path, _dir) = opened("one\n");
    write(&path, "two\n", 2_000);

    assert!(follow(&buffer));
    assert_eq!(text(&buffer), "two\n");
    assert!(!buffer.read().is_modified());
    assert!(check(&buffer).is_none(), "once");
}

struct Spans;

impl MarkNamespace for Spans {
    const NAME: &'static str = "test.disk.spans";
    type Payload = ();
}

#[test]
fn a_reindent_on_disk_leaves_cursors_and_marks_on_their_text() {
    let before = "fn main() {\nprintln!(\"hi\");\n}\n";
    let after = "fn main() {\n    println!(\"hi\");\n}\n";
    let (buffer, path, _dir) = opened(before);
    let println = before.find("println").expect("println");
    let hi = before.find("hi").expect("hi");
    let mark = buffer
        .write()
        .marks_mut()
        .get_mut::<Spans>()
        .insert(MarkRange { start: println, end: println + 7 }, ());
    write(&path, after, 2_000);

    assert!(follow(&buffer));

    let edits = buffer.write().take_pending_edits();
    let cursor = edits.iter().fold(Selection::point(hi), |cursor, edit| cursor.map(&edit.changes));
    assert_eq!(&after[cursor.primary().head..][..2], "hi");
    let range = buffer.read().marks().resolve(mark).expect("kept").range;
    assert_eq!(&after[range.start..range.end], "println");
}

#[test]
fn a_rewrite_within_one_clock_tick_is_seen_by_its_length() {
    let (buffer, path, _dir) = opened("one\n");
    write(&path, "three\n", 1_000);

    assert!(follow(&buffer));
    assert_eq!(text(&buffer), "three\n");
}

#[test]
fn a_file_rewritten_with_the_same_text_is_read_once() {
    let (buffer, path, _dir) = opened("one\n");
    write(&path, "one\n", 2_000);

    assert!(!follow(&buffer), "nothing to change");
    assert!(check(&buffer).is_none(), "and not read again");
}

#[test]
fn unsaved_changes_are_kept_over_the_file() {
    let (buffer, path, _dir) = opened("one\n");
    type_into(&buffer, "x");
    write(&path, "two\n", 2_000);

    let Some(DiskChange::Conflicted { stamp }) = check(&buffer) else { panic!("a conflict") };
    assert_eq!(stamp.modified, SystemTime::UNIX_EPOCH + Duration::from_secs(2_000));
    assert_eq!(text(&buffer), "xone\n");
}

#[test]
fn an_edit_made_after_the_diff_is_kept_by_diffing_again() {
    let (buffer, path, _dir) = opened("one\ntwo\n");
    write(&path, "one\n2\n", 2_000);
    let Some(DiskChange::Changed(reload)) = check(&buffer) else { panic!("a change") };
    type_into(&buffer, "x");

    buffer.write().reload(reload, &LanguageRegistry::default()).expect("reloaded");

    assert_eq!(text(&buffer), "one\n2\n", "the file wins: a reload makes the text the file's");
}

#[test]
fn a_look_during_a_save_waits_for_it_and_skips_what_it_wrote() {
    let (buffer, path, _dir) = opened("one\n");
    let saving = buffer.read().saving();
    let held = saving.try_lock().expect("free");

    let found = std::thread::scope(|scope| {
        let looking = scope.spawn(|| check(&buffer));
        write(&path, "two\n", 2_000);
        buffer.write().saved_stamp = fs::metadata(&path).ok().as_ref().and_then(FileStamp::of);
        drop(held);
        looking.join().expect("looked")
    });

    assert!(found.is_none());
}

#[test]
fn a_change_made_during_a_save_is_seen_once_it_ends() {
    let (buffer, path, _dir) = opened("one\n");
    let saving = buffer.read().saving();
    let held = saving.try_lock().expect("free");

    let found = std::thread::scope(|scope| {
        let looking = scope.spawn(|| check(&buffer));
        write(&path, "two\n", 2_000);
        drop(held);
        looking.join().expect("looked")
    });

    assert!(matches!(found, Some(DiskChange::Changed(_))));
}

#[test]
fn a_deleted_file_is_reported_and_its_text_kept() {
    let (buffer, path, _dir) = opened("one\n");
    fs::remove_file(&path).expect("delete");

    assert!(matches!(check(&buffer), Some(DiskChange::Missing)));
    assert_eq!(text(&buffer), "one\n");
}

#[test]
fn a_file_put_back_as_it_was_after_a_deletion_is_read_again() {
    let (buffer, path, _dir) = opened("one\n");
    fs::remove_file(&path).expect("delete");
    assert!(matches!(check(&buffer), Some(DiskChange::Missing)));
    buffer.write().exists = false;
    write(&path, "one\n", 1_000);

    let Some(DiskChange::Changed(reload)) = check(&buffer) else { panic!("a change") };
    buffer.write().reload(reload, &LanguageRegistry::default()).expect("reloaded");

    assert!(buffer.read().exists);
}

#[test]
fn a_file_that_never_existed_is_not_reported_missing() {
    let dir = tempfile::tempdir().expect("tempdir");
    let buffer = Buffer::builder().from_file(dir.path().join("new.txt")).build().expect("load");

    assert!(check(&SharedBuffer::new(buffer)).is_none());
}
