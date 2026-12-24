use std::fs;
use std::path::Path;
use std::slice;
use std::sync::mpsc;
use std::sync::mpsc::Receiver;
use std::time::Duration;
use std::time::Instant;

use notify::event::AccessKind;
use notify::event::AccessMode;
use notify::event::CreateKind;
use notify::event::DataChange;
use notify::event::Flag;
use notify::event::ModifyKind;
use notify::event::RenameMode;

use super::*;

/// The longest a test waits to hear something, generous for a loaded machine.
const WAIT: Duration = Duration::from_secs(10);

fn watcher() -> FileWatcher {
    FileWatcher::new().expect("watcher")
}

/// Watches `spec`, handing back what it hears without waiting for it to be in place.
fn ask(watcher: &FileWatcher, spec: WatchSpec) -> (Watch, Receiver<WatchEvent>) {
    let (heard, hearing) = mpsc::channel();
    let watch = watcher.watch(spec, move |event| {
        let _ = heard.send(event);
    });
    (watch, hearing)
}

/// Watches `spec`, handing back what it hears from the moment it is in place.
fn listen(watcher: &FileWatcher, spec: WatchSpec) -> (Watch, Receiver<WatchEvent>) {
    let (watch, hearing) = ask(watcher, spec);
    assert_eq!(hearing.recv_timeout(WAIT), Ok(WatchEvent::Ready));
    (watch, hearing)
}

/// Every change heard until `path` is heard as `kind`, that one included.
fn until(hearing: &Receiver<WatchEvent>, path: &Path, kind: ChangeKind) -> Vec<FileChange> {
    let deadline = Instant::now() + WAIT;
    let mut heard = Vec::new();
    loop {
        match hearing.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            Ok(WatchEvent::Changed(changes)) => heard.extend(changes),
            Ok(_) => continue,
            Err(_) => panic!("never heard {kind:?} at {path:?}; heard {heard:?}"),
        }
        if heard.iter().any(|change| change.path == path && change.kind == kind) {
            return heard;
        }
    }
}

/// Waits until a watch is told to look again.
fn until_rescan(hearing: &Receiver<WatchEvent>) {
    let deadline = Instant::now() + WAIT;
    loop {
        match hearing.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            Ok(WatchEvent::Rescan) => return,
            Ok(_) => continue,
            Err(_) => panic!("never told to look again"),
        }
    }
}

fn event(kind: EventKind, paths: &[&str]) -> Event {
    paths.iter().fold(Event::new(kind), |event, path| event.add_path(PathBuf::from(path)))
}

fn hear_all(events: impl IntoIterator<Item = Event>) -> HashMap<PathBuf, Seen> {
    let mut batch = Batch::default();
    for event in events {
        batch.hear(event, Instant::now(), SystemTime::now());
    }
    batch.heard
}

fn registration(spec: WatchSpec, since: SystemTime) -> Registration {
    let root = Some(spec.root.clone());
    Registration { spec, root, since, on_event: Box::new(|_| {}) }
}

/// A file in `dir`, born now, as a judge of creations would see it.
fn born_now(dir: &Path) -> PathBuf {
    let path = dir.join("a.txt");
    fs::write(&path, "a").expect("write");
    path
}

/// Whether this system keeps birth times for the files at `path`.
fn keeps_birth_times(path: &Path) -> bool {
    fs::metadata(path).and_then(|metadata| metadata.created()).is_ok()
}

#[test]
fn a_tree_watch_hears_changes_however_deep() {
    let watcher = watcher();
    let root = tempfile::tempdir().expect("tempdir");
    let (_watch, hearing) = listen(&watcher, WatchSpec::tree(root.path()));

    let deep = root.path().join("a/b");
    fs::create_dir_all(&deep).expect("mkdir");
    fs::write(deep.join("c.txt"), "c").expect("write");

    until(&hearing, &deep.join("c.txt"), ChangeKind::Created);
}

#[test]
fn a_change_and_a_deletion_are_told_apart() {
    let watcher = watcher();
    let root = tempfile::tempdir().expect("tempdir");
    let path = root.path().join("a.txt");
    fs::write(&path, "one").expect("write");
    let (_watch, hearing) = listen(&watcher, WatchSpec::tree(root.path()));

    fs::write(&path, "two").expect("change");
    until(&hearing, &path, ChangeKind::Changed);
    fs::remove_file(&path).expect("delete");
    until(&hearing, &path, ChangeKind::Deleted);
}

#[test]
fn a_file_renamed_into_place_is_created_there() {
    let watcher = watcher();
    let root = tempfile::tempdir().expect("tempdir");
    let (from, to) = (root.path().join("old.txt"), root.path().join("new.txt"));
    fs::write(&from, "a").expect("write");
    let (_watch, hearing) = listen(&watcher, WatchSpec::tree(root.path()));

    fs::rename(&from, &to).expect("rename");

    until(&hearing, &to, ChangeKind::Created);
}

#[test]
fn a_directory_moved_in_is_created_with_everything_in_it() {
    let watcher = watcher();
    let (outside, root) =
        (tempfile::tempdir().expect("tempdir"), tempfile::tempdir().expect("tempdir"));
    fs::create_dir_all(outside.path().join("pkg/src")).expect("mkdir");
    fs::write(outside.path().join("pkg/src/lib.rs"), "lib").expect("write");
    let (_watch, hearing) = listen(&watcher, WatchSpec::tree(root.path()));

    fs::rename(outside.path().join("pkg"), root.path().join("pkg")).expect("move in");

    until(&hearing, &root.path().join("pkg/src/lib.rs"), ChangeKind::Created);
}

#[test]
fn a_directory_watch_hears_only_its_own_entries() {
    let watcher = watcher();
    let root = tempfile::tempdir().expect("tempdir");
    let sub = root.path().join("sub");
    fs::create_dir(&sub).expect("mkdir");
    let (_watch, hearing) = listen(&watcher, WatchSpec::directory(root.path()));

    fs::write(sub.join("deep.txt"), "deep").expect("write deep");
    fs::write(root.path().join("top.txt"), "top").expect("write top");

    let heard = until(&hearing, &root.path().join("top.txt"), ChangeKind::Created);
    assert!(heard.iter().all(|change| change.path.parent() == Some(root.path())), "{heard:?}");
}

#[test]
fn an_ignored_directory_is_not_heard() {
    let watcher = watcher();
    let root = tempfile::tempdir().expect("tempdir");
    let spec = WatchSpec::tree(root.path()).ignoring(["**/target"]).expect("valid globs");
    let (_watch, hearing) = listen(&watcher, spec);

    fs::create_dir_all(root.path().join("target/debug")).expect("mkdir");
    fs::write(root.path().join("target/debug/out.rs"), "out").expect("write ignored");
    fs::write(root.path().join("lib.rs"), "lib").expect("write");

    let heard = until(&hearing, &root.path().join("lib.rs"), ChangeKind::Created);
    assert!(heard.iter().all(|change| !change.path.starts_with(root.path().join("target"))));
}

#[test]
fn a_dropped_watch_hears_nothing_more() {
    let watcher = watcher();
    let (dropped, kept) =
        (tempfile::tempdir().expect("tempdir"), tempfile::tempdir().expect("tempdir"));
    let (watch, unheard) = listen(&watcher, WatchSpec::tree(dropped.path()));
    drop(watch);
    let (_watch, hearing) = listen(&watcher, WatchSpec::tree(kept.path()));

    fs::write(dropped.path().join("a.txt"), "a").expect("write dropped");
    fs::write(kept.path().join("b.txt"), "b").expect("write kept");

    until(&hearing, &kept.path().join("b.txt"), ChangeKind::Created);
    // Whatever the batch held has been handed out once a later watch is in place.
    let _later = listen(&watcher, WatchSpec::directory(kept.path()));
    assert!(unheard.try_recv().is_err());
}

#[test]
fn a_watch_inside_a_tree_moved_away_and_back_looks_again() {
    let watcher = watcher();
    let parent = tempfile::tempdir().expect("tempdir");
    let (root, away) = (parent.path().join("root"), parent.path().join("away"));
    fs::create_dir_all(root.join("src")).expect("mkdir");
    let (_tree, _tree_heard) = listen(&watcher, WatchSpec::tree(&root));
    let (_watch, hearing) = listen(&watcher, WatchSpec::directory(root.join("src")));

    fs::rename(&root, &away).expect("move away");
    fs::write(away.join("src/a.rs"), "a").expect("write while away");
    fs::rename(&away, &root).expect("move back");

    until_rescan(&hearing);
    fs::write(root.join("src/b.rs"), "b").expect("write once back");
    until(&hearing, &root.join("src/b.rs"), ChangeKind::Created);
}

#[test]
fn a_root_that_is_not_there_yet_is_watched_once_it_is() {
    let watcher = watcher();
    let parent = tempfile::tempdir().expect("tempdir");
    let root = parent.path().join("later");
    let (_watch, hearing) = ask(&watcher, WatchSpec::directory(&root));
    // Asked for before the root is made: the watcher takes what it is asked in order.
    let _later = listen(&watcher, WatchSpec::directory(parent.path()));

    fs::create_dir(&root).expect("mkdir");
    until_rescan(&hearing);
    fs::write(root.join("a.txt"), "a").expect("write");

    until(&hearing, &root.join("a.txt"), ChangeKind::Created);
}

#[test]
fn a_deleted_root_is_looked_at_again_and_watched_again_once_it_is_back() {
    let watcher = watcher();
    let parent = tempfile::tempdir().expect("tempdir");
    let root = parent.path().join("sub");
    fs::create_dir(&root).expect("mkdir");
    let (_watch, hearing) = listen(&watcher, WatchSpec::directory(&root));

    fs::remove_dir(&root).expect("delete");
    until_rescan(&hearing);
    fs::create_dir(&root).expect("back");
    until_rescan(&hearing);
    fs::write(root.join("a.txt"), "a").expect("write");

    until(&hearing, &root.join("a.txt"), ChangeKind::Created);
}

#[cfg(unix)]
#[test]
fn changes_are_named_under_the_root_as_asked() {
    let watcher = watcher();
    let parent = tempfile::tempdir().expect("tempdir");
    let (real, link) = (parent.path().join("real"), parent.path().join("link"));
    fs::create_dir(&real).expect("mkdir");
    std::os::unix::fs::symlink(&real, &link).expect("link");
    let (_watch, hearing) = listen(&watcher, WatchSpec::tree(&link));

    fs::write(real.join("a.txt"), "a").expect("write");

    until(&hearing, &link.join("a.txt"), ChangeKind::Created);
}

#[test]
fn a_directory_inside_a_tree_keeps_hearing_once_the_tree_is_dropped() {
    let watcher = watcher();
    let root = tempfile::tempdir().expect("tempdir");
    let sub = root.path().join("sub");
    fs::create_dir(&sub).expect("mkdir");
    let (tree, _tree_heard) = listen(&watcher, WatchSpec::tree(root.path()));
    let (_watch, hearing) = listen(&watcher, WatchSpec::directory(&sub));

    drop(tree);
    until_rescan(&hearing);
    fs::write(sub.join("a.txt"), "a").expect("write");

    until(&hearing, &sub.join("a.txt"), ChangeKind::Created);
}

#[test]
fn two_watches_on_one_root_both_hear() {
    let watcher = watcher();
    let root = tempfile::tempdir().expect("tempdir");
    let (_tree, tree_heard) = listen(&watcher, WatchSpec::tree(root.path()));
    let (_dir, dir_heard) = listen(&watcher, WatchSpec::directory(root.path()));

    fs::write(root.path().join("a.txt"), "a").expect("write");

    until(&tree_heard, &root.path().join("a.txt"), ChangeKind::Created);
    until(&dir_heard, &root.path().join("a.txt"), ChangeKind::Created);
}

#[test]
fn a_spec_walks_what_it_covers_and_nothing_it_ignores() {
    let root = tempfile::tempdir().expect("tempdir");
    fs::create_dir_all(root.path().join("src/deep")).expect("mkdir");
    fs::create_dir_all(root.path().join("node_modules/pkg")).expect("mkdir");
    fs::write(root.path().join("src/deep/a.rs"), "a").expect("write");
    fs::write(root.path().join("node_modules/pkg/b.js"), "b").expect("write");

    let spec =
        WatchSpec::tree(root.path()).ignoring(["**/node_modules/*/**"]).expect("valid globs");
    let mut walked = spec.walk();
    walked.sort();

    let expected: Vec<PathBuf> =
        ["node_modules", "node_modules/pkg", "src", "src/deep", "src/deep/a.rs"]
            .iter()
            .map(|path| root.path().join(path))
            .collect();
    assert_eq!(walked, expected);
}

#[test]
fn a_spec_covers_its_entries_to_its_depth_and_not_its_root() {
    let directory = WatchSpec::directory("/r");
    let tree = WatchSpec::tree("/r").ignoring(["**/target"]).expect("valid globs");

    assert!(directory.covers(Path::new("/r/a")));
    assert!(!directory.covers(Path::new("/r/a/b")));
    assert!(tree.covers(Path::new("/r/a/b")));
    assert!(!tree.covers(Path::new("/r")));
    assert!(!tree.covers(Path::new("/rr/a")));
    assert!(!tree.covers(Path::new("/r/target/debug/a.rs")), "under an ignored directory");
}

#[test]
fn reads_are_not_heard() {
    let heard = hear_all([event(EventKind::Access(AccessKind::Open(AccessMode::Read)), &["/a"])]);

    assert!(heard.is_empty());
}

#[test]
fn a_write_closed_is_heard_as_written() {
    let heard = hear_all([event(EventKind::Access(AccessKind::Close(AccessMode::Write)), &["/a"])]);

    assert_eq!(heard[Path::new("/a")], Seen { written: true, ..Seen::NOTHING });
}

#[test]
fn a_rename_creates_where_it_went_and_removes_where_it_came_from() {
    let heard =
        hear_all([event(EventKind::Modify(ModifyKind::Name(RenameMode::Both)), &["/from", "/to"])]);

    assert_eq!(heard[Path::new("/from")], Seen::REMOVED);
    assert_eq!(heard[Path::new("/to")], Seen::CREATED);
}

#[test]
fn a_creation_is_not_undone_by_a_later_change() {
    let heard = hear_all([
        event(EventKind::Create(CreateKind::File), &["/a"]),
        event(EventKind::Modify(ModifyKind::Data(DataChange::Content)), &["/a"]),
    ]);

    assert_eq!(heard[Path::new("/a")], Seen { written: true, ..Seen::CREATED });
}

#[test]
fn a_rescan_loses_changes_everywhere() {
    let mut batch = Batch::default();
    batch.hear(
        Event::new(EventKind::Other).set_flag(Flag::Rescan),
        Instant::now(),
        SystemTime::now(),
    );

    assert_eq!(batch.lost, [None]);
    assert!(batch.due().is_some());
}

#[test]
fn a_batch_waits_for_changes_to_stop_but_not_forever() {
    let start = Instant::now();
    let mut batch = Batch::default();
    assert_eq!(batch.due(), None);

    batch.touch(start);
    assert_eq!(batch.due(), Some(start + SETTLE));
    batch.touch(start + LONGEST);
    assert_eq!(batch.due(), Some(start + LONGEST));
}

#[test]
fn a_path_gone_by_the_batch_is_deleted() {
    let root = tempfile::tempdir().expect("tempdir");

    let heard = Heard::of(root.path().join("never"), Seen::CREATED, Creations::Trusted);

    assert_eq!(heard.change.kind, ChangeKind::Deleted);
}

#[test]
fn a_creation_heard_where_kinds_are_trusted_is_taken_at_its_word() {
    let root = tempfile::tempdir().expect("tempdir");
    let path = born_now(root.path());

    let heard = Heard::of(path.clone(), Seen::CREATED, Creations::Trusted);

    assert_eq!(heard, Heard { change: FileChange { path, kind: ChangeKind::Created }, born: None });
}

#[test]
fn a_file_born_long_before_its_batch_was_changed_whatever_was_heard() {
    let root = tempfile::tempdir().expect("tempdir");
    let path = born_now(root.path());
    if !keeps_birth_times(&path) {
        return;
    }
    let creations = Creations::ByBirth { began: SystemTime::now() + LONGEST * 2 };

    let heard = Heard::of(path, Seen { written: true, ..Seen::CREATED }, creations);

    assert_eq!(heard.change.kind, ChangeKind::Changed);
}

#[test]
fn a_file_moved_in_or_found_in_a_new_directory_was_created_whenever_it_was_born() {
    let root = tempfile::tempdir().expect("tempdir");
    let path = born_now(root.path());
    let creations = Creations::ByBirth { began: SystemTime::now() + LONGEST * 2 };
    let renamed = Seen { removed: true, renamed: true, ..Seen::NOTHING };
    let walked = Seen { walked: true, ..Seen::NOTHING };

    for seen in [renamed, walked] {
        let heard = Heard::of(path.clone(), seen, creations);
        assert_eq!(
            heard,
            Heard {
                change: FileChange { path: path.clone(), kind: ChangeKind::Created },
                born: None
            }
        );
    }
}

#[test]
fn a_file_born_before_its_watch_began_was_changed_as_far_as_the_watch_knows() {
    let born = SystemTime::UNIX_EPOCH + Duration::from_secs(100);
    let watch = registration(WatchSpec::tree("/r"), born + Duration::from_secs(1));
    let heard = |born| Heard {
        change: FileChange { path: PathBuf::from("/r/a.txt"), kind: ChangeKind::Created },
        born,
    };
    let kind = |born| watch.hear(&heard(born)).map(|change| change.kind);

    assert_eq!(kind(Some(born)), Some(ChangeKind::Changed));
    assert_eq!(kind(Some(born + Duration::from_secs(2))), Some(ChangeKind::Created));
    assert_eq!(kind(None), Some(ChangeKind::Created));
}

#[test]
fn changes_lost_above_or_below_a_root_are_its_own() {
    let watch = registration(WatchSpec::tree("/r/a"), SystemTime::now());

    assert!(watch.lost(None));
    assert!(watch.lost(Some(Path::new("/r"))));
    assert!(watch.lost(Some(Path::new("/r/a/b"))));
    assert!(!watch.lost(Some(Path::new("/r/b"))));
}

#[test]
fn a_root_inside_a_watched_tree_needs_no_watch_of_its_own() {
    let wanted = wanted(
        [
            (Path::new("/a"), Depth::Tree),
            (Path::new("/a/b"), Depth::Directory),
            (Path::new("/a/c"), Depth::Tree),
            (Path::new("/d"), Depth::Directory),
            (Path::new("/d"), Depth::Tree),
            (Path::new("/e"), Depth::Directory),
        ],
        &HashSet::new(),
    );

    let expected = HashMap::from([
        (PathBuf::from("/a"), Depth::Tree),
        (PathBuf::from("/d"), Depth::Tree),
        (PathBuf::from("/e"), Depth::Directory),
    ]);
    assert_eq!(wanted, expected);
}

#[test]
fn a_root_inside_an_open_tree_keeps_a_watch_of_its_own() {
    let open = HashSet::from([PathBuf::from("/a")]);
    let wanted =
        wanted([(Path::new("/a"), Depth::Tree), (Path::new("/a/b"), Depth::Directory)], &open);

    let expected = HashMap::from([
        (PathBuf::from("/a"), Depth::Tree),
        (PathBuf::from("/a/b"), Depth::Directory),
    ]);
    assert_eq!(wanted, expected);
}

#[test]
fn a_read_does_not_start_a_batch_judged_by_birth() {
    let mut batch = Batch::default();
    let read = event(EventKind::Access(AccessKind::Open(AccessMode::Read)), &["/a"]);

    batch.hear(read, Instant::now(), SystemTime::UNIX_EPOCH);

    assert_eq!(batch.began, None);
}

fn watching() -> Watching {
    Watching::new(mpsc::channel().0)
}

fn held(entries: &[(&str, Depth, Via)]) -> HashMap<PathBuf, (Depth, Via)> {
    entries.iter().map(|(root, depth, via)| (PathBuf::from(root), (*depth, *via))).collect()
}

fn not_found(path: &Path) -> notify::Error {
    notify::Error::new(ErrorKind::PathNotFound).add_path(path.to_path_buf())
}

#[test]
fn only_the_watch_limit_leaves_a_tree_partly_watched() {
    let root = tempfile::tempdir().expect("tempdir");
    let (tree, sub) = (root.path().to_path_buf(), root.path().join("gone"));
    let limit = || Err(notify::Error::new(ErrorKind::MaxFilesWatch).add_path(sub.clone()));
    let denied = notify::Error::io(io::Error::from(io::ErrorKind::PermissionDenied));

    let mut added = Added::default();
    assert!(added.add(tree.clone(), Depth::Tree, Ok(())));
    assert!(added.add(tree.clone(), Depth::Tree, limit()));
    assert!(!added.add(tree.clone(), Depth::Tree, Err(not_found(&sub))));
    assert!(!added.add(tree.clone(), Depth::Tree, Err(denied.add_path(sub.clone()))));

    assert_eq!(added.taken, [(tree.clone(), Depth::Tree), (tree.clone(), Depth::Tree)]);
    assert_eq!(added.limited, slice::from_ref(&tree));
    assert_eq!(added.refused, [(tree, Depth::Tree)]);
}

#[test]
fn a_directory_is_refused_unless_it_is_not_there_yet() {
    let parent = tempfile::tempdir().expect("tempdir");
    let (there, missing) = (parent.path().to_path_buf(), parent.path().join("missing"));
    let limit = Err(notify::Error::new(ErrorKind::MaxFilesWatch).add_path(there.clone()));

    let mut added = Added::default();
    assert!(!added.add(missing.clone(), Depth::Directory, Err(not_found(&missing))));
    assert!(!added.add(there.clone(), Depth::Directory, Err(not_found(&there))));
    assert!(!added.add(there.clone(), Depth::Directory, limit));

    assert!(added.taken.is_empty() && added.limited.is_empty());
    assert_eq!(added.refused, [(there.clone(), Depth::Directory), (there, Depth::Directory)]);
}

#[test]
fn the_watch_limit_cuts_only_the_native_trees_holding_what_it_names() {
    let mut watching = watching();
    watching.backends.watched = held(&[
        ("/a", Depth::Tree, Via::Native),
        ("/a/b", Depth::Tree, Via::Native),
        ("/a/b/c", Depth::Directory, Via::Native),
        ("/a/b/c/d", Depth::Tree, Via::Refused),
        ("/e", Depth::Tree, Via::Native),
    ]);
    watching.limited.insert(PathBuf::from("/a"));

    watching.limit_reached(&[PathBuf::from("/a/b/c/d/deep")]);

    assert_eq!(watching.limited, HashSet::from(["/a", "/a/b"].map(PathBuf::from)));
    assert_eq!(watching.batch.lost, [Some(PathBuf::from("/a/b"))]);
    watching.limit_reached(&[]);
    assert!(watching.limited.contains(Path::new("/e")));
}

#[test]
fn roots_under_a_tree_taken_down_go_with_it_where_trees_share_watches() {
    let watched = held(&[
        ("/a", Depth::Tree, Via::Native),
        ("/a/b", Depth::Directory, Via::Native),
        ("/a/p", Depth::Directory, Via::Polling),
        ("/c", Depth::Tree, Via::Native),
    ]);
    let wanted = HashMap::from([
        (PathBuf::from("/a/b"), Depth::Directory),
        (PathBuf::from("/c"), Depth::Tree),
    ]);

    let shared = going(&watched, &wanted, &HashSet::new(), true);
    let apart = going(&watched, &wanted, &HashSet::new(), false);

    let gone = |going: HashMap<PathBuf, (Depth, Via)>| {
        let mut roots: Vec<PathBuf> = going.into_keys().collect();
        roots.sort();
        roots
    };
    assert_eq!(gone(shared), ["/a", "/a/b", "/a/p"].map(PathBuf::from));
    assert_eq!(gone(apart), ["/a", "/a/p"].map(PathBuf::from));
}

#[test]
fn a_root_under_a_tree_that_stays_keeps_its_watch() {
    let watched = held(&[
        ("/a", Depth::Tree, Via::Native),
        ("/a/t", Depth::Tree, Via::Native),
        ("/a/t/d", Depth::Directory, Via::Native),
    ]);
    let wanted = HashMap::from([
        (PathBuf::from("/a"), Depth::Tree),
        (PathBuf::from("/a/t/d"), Depth::Directory),
    ]);

    let gone = going(&watched, &wanted, &HashSet::new(), true);

    assert_eq!(gone.into_keys().collect::<Vec<_>>(), [PathBuf::from("/a/t")]);
    assert!(sheltered(Path::new("/a/t"), &held(&[("/a", Depth::Tree, Via::Native)])));
    assert!(!sheltered(Path::new("/a/t"), &held(&[("/a", Depth::Tree, Via::Refused)])));
    assert!(!sheltered(Path::new("/a"), &held(&[("/a", Depth::Tree, Via::Native)])));
}

#[test]
fn watches_a_dropped_tree_reached_look_again_once_and_only_after_they_are_ready() {
    let mut watching = watching();
    let ids = [WatchId(0), WatchId(1), WatchId(2), WatchId(3)];
    let specs = [
        WatchSpec::directory("/t/d"),
        WatchSpec::directory("/t/new"),
        WatchSpec::directory("/elsewhere"),
        WatchSpec::directory("/r"),
    ];
    for (id, spec) in ids.into_iter().zip(specs) {
        watching.registrations.insert(id, registration(spec, SystemTime::now()));
    }
    watching.unready.push((ids[1], WatchEvent::Ready));
    let applied = Applied {
        dropped: vec![(PathBuf::from("/t"), Depth::Tree)],
        restarted: vec![PathBuf::from("/r")],
        ..Applied::default()
    };

    watching.look_again(&applied);
    watching.look_again(&applied);

    let mut unready = watching.unready.clone();
    unready.sort_by_key(|(id, _)| id.0);
    let expected =
        [(ids[0], WatchEvent::Rescan), (ids[1], WatchEvent::Ready), (ids[3], WatchEvent::Rescan)];
    assert_eq!(unready, expected);
}

#[test]
fn a_directory_dropped_on_its_own_reaches_only_its_own_watches() {
    let mut watching = watching();
    for (id, root) in [(0, "/d"), (1, "/d/inner")] {
        let registration = registration(WatchSpec::directory(root), SystemTime::now());
        watching.registrations.insert(WatchId(id), registration);
    }
    let applied =
        Applied { dropped: vec![(PathBuf::from("/d"), Depth::Directory)], ..Applied::default() };

    watching.look_again(&applied);

    assert_eq!(watching.unready, [(WatchId(0), WatchEvent::Rescan)]);
}

#[test]
fn a_pattern_that_is_not_a_glob_is_refused() {
    let refused = WatchSpec::tree("/r").ignoring(["a[b"]).expect_err("not a glob");
    let shown = keydo_stdx::error::with_causes(&refused);
    assert!(shown.starts_with("Invalid glob: "), "{shown}");
    assert_eq!(shown.matches("a[b").count(), 1, "the pattern is named once: {shown}");
}
