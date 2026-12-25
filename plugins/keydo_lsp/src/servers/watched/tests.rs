use std::time::Duration;

use serde_json::Value;
use serde_json::json;

use super::*;

fn options(options: Value) -> DidChangeWatchedFilesRegistrationOptions {
    serde_json::from_value(options).expect("registration options")
}

fn read(root: &str, raw: Value) -> Vec<Pattern> {
    patterns(Path::new(root), options(raw)).expect("readable")
}

fn change(path: &str, kind: ChangeKind) -> FileChange {
    FileChange { path: PathBuf::from(path), kind }
}

fn teller(glob: &str) -> (Teller, mpsc::UnboundedReceiver<Message>) {
    let (outgoing, received) = mpsc::unbounded_channel();
    let teller = Teller {
        spec: WatchSpec::directory("/work"),
        patterns: read("/work", json!({ "watchers": [{ "globPattern": glob }] })),
        outgoing,
        telling: Mutex::default(),
    };
    (teller, received)
}

#[test]
fn a_plain_pattern_is_watched_from_the_root() {
    let patterns = read("/work", json!({ "watchers": [{ "globPattern": "**/*.rs" }] }));

    assert_eq!(patterns[0].base, Path::new("/work"));
    assert_eq!(patterns[0].depth, Depth::Tree);
    assert!(patterns[0].matches(Path::new("/work/src/a.rs"), ChangeKind::Changed));
    assert!(!patterns[0].matches(Path::new("/work/src/a.txt"), ChangeKind::Changed));
    assert!(!patterns[0].matches(Path::new("/elsewhere/a.rs"), ChangeKind::Changed));
}

#[test]
fn an_absolute_pattern_is_watched_from_its_literal_directories() {
    let patterns = read("/work", json!({ "watchers": [{ "globPattern": "/other/src/**/*.go" }] }));

    assert_eq!(patterns[0].base, Path::new("/other/src"));
    assert!(patterns[0].matches(Path::new("/other/src/x/a.go"), ChangeKind::Created));
}

#[test]
fn a_relative_pattern_is_watched_from_its_base() {
    let patterns = read(
        "/work",
        json!({ "watchers": [
                { "globPattern": { "baseUri": "file:///lib", "pattern": "Cargo.toml" } },
                { "globPattern": {
                    "baseUri": { "uri": "file:///ws", "name": "ws" },
                    "pattern": "pkg/*.{ts,js}",
                } },
            ] }),
    );

    assert_eq!(patterns[0].base, Path::new("/lib"));
    assert_eq!(patterns[0].depth, Depth::Directory);
    assert!(patterns[0].matches(Path::new("/lib/Cargo.toml"), ChangeKind::Changed));
    assert_eq!(patterns[1].base, Path::new("/ws/pkg"));
    assert!(patterns[1].matches(Path::new("/ws/pkg/a.js"), ChangeKind::Deleted));
    assert!(!patterns[1].matches(Path::new("/ws/pkg/deep/a.js"), ChangeKind::Deleted));
}

#[test]
fn patterns_under_a_watched_tree_share_its_watch() {
    let patterns = read(
        "/work",
        json!({ "watchers": [
                { "globPattern": { "baseUri": "file:///work", "pattern": "**/Cargo.toml" } },
                { "globPattern": "/work/Cargo.toml" },
                { "globPattern": "src/**/*.rs" },
                { "globPattern": "/elsewhere/Cargo.toml" },
                { "globPattern": "/work-b/**/*.rs" },
            ] }),
    );

    let groups: HashMap<_, _> =
        grouped(patterns).into_iter().map(|(key, patterns)| (key, patterns.len())).collect();

    assert_eq!(
        groups,
        HashMap::from([
            ((PathBuf::from("/elsewhere"), Depth::Directory), 1),
            ((PathBuf::from("/work"), Depth::Tree), 3),
            ((PathBuf::from("/work-b"), Depth::Tree), 1),
        ])
    );
}

#[test]
fn only_the_kinds_asked_for_are_told() {
    let patterns = read("/work", json!({ "watchers": [{ "globPattern": "*.rs", "kind": 4 }] }));

    let told = told(
        &patterns,
        &[change("/work/a.rs", ChangeKind::Changed), change("/work/b.rs", ChangeKind::Deleted)],
    );

    let Some(Message::Notification { method, params }) = told else { panic!("told") };
    assert_eq!(method, METHOD);
    assert_eq!(params, json!({ "changes": [{ "uri": "file:///work/b.rs", "type": 3 }] }));
}

#[test]
fn nothing_asked_for_tells_nothing() {
    let patterns = read("/work", json!({ "watchers": [{ "globPattern": "*.rs" }] }));

    assert!(told(&patterns, &[change("/work/a.txt", ChangeKind::Created)]).is_none());
}

/// Stamps a moment `seconds` into the epoch for each path.
fn stamps(entries: &[(&str, u64)]) -> Stamps {
    entries
        .iter()
        .map(|(path, seconds)| {
            (PathBuf::from(path), Some(SystemTime::UNIX_EPOCH + Duration::from_secs(*seconds)))
        })
        .collect()
}

/// Every change told, as `(uri, type)`, across every notification sent so far.
fn told_changes(received: &mut mpsc::UnboundedReceiver<Message>) -> Vec<(String, u64)> {
    let mut changes = Vec::new();
    while let Ok(Message::Notification { params, .. }) = received.try_recv() {
        for change in params["changes"].as_array().expect("changes") {
            let uri = change["uri"].as_str().expect("a uri").to_string();
            changes.push((uri, change["type"].as_u64().expect("a type")));
        }
    }
    changes
}

#[test]
fn the_first_look_learns_what_is_there_and_tells_nothing() {
    let (teller, mut received) = teller("*.rs");

    assert!(!teller.looked(stamps(&[("/work/a.rs", 1)])));

    assert!(told_changes(&mut received).is_empty());
    assert_eq!(teller.telling().known, Some(stamps(&[("/work/a.rs", 1)])));
}

#[test]
fn a_look_tells_only_what_differs_from_what_the_server_knows() {
    let (teller, mut received) = teller("*.rs");
    teller.looked(stamps(&[("/work/a.rs", 1), ("/work/b.rs", 1), ("/work/same.rs", 1)]));

    teller.looked(stamps(&[("/work/a.rs", 2), ("/work/c.rs", 1), ("/work/same.rs", 1)]));

    let expected = [
        ("file:///work/a.rs".to_string(), 2),
        ("file:///work/b.rs".to_string(), 3),
        ("file:///work/c.rs".to_string(), 1),
    ];
    assert_eq!(told_changes(&mut received), expected);
}

#[test]
fn a_look_tells_only_the_kinds_asked_for() {
    let (outgoing, mut received) = mpsc::unbounded_channel();
    let options = json!({ "watchers": [
            { "globPattern": "*.toml", "kind": 1 },
            { "globPattern": "*.lock", "kind": 4 },
        ] });
    let teller = Teller {
        spec: WatchSpec::directory("/work"),
        patterns: read("/work", options),
        outgoing,
        telling: Mutex::default(),
    };
    teller.looked(stamps(&[("/work/Cargo.toml", 1), ("/work/Cargo.lock", 1)]));

    teller.looked(stamps(&[("/work/Cargo.toml", 2), ("/work/new.toml", 1)]));

    let expected =
        [("file:///work/Cargo.lock".to_string(), 3), ("file:///work/new.toml".to_string(), 1)];
    assert_eq!(told_changes(&mut received), expected);
}

#[test]
fn a_change_heard_during_a_look_is_told_after_what_the_look_found() {
    let (teller, mut received) = teller("*.rs");
    teller.looked(stamps(&[("/work/a.rs", 1)]));
    teller.telling().looking = true;

    teller.changed(&[change("/work/a.rs", ChangeKind::Deleted)]);
    assert!(told_changes(&mut received).is_empty());
    assert!(!teller.looked(stamps(&[("/work/a.rs", 2)])));
    teller.changed(&[change("/work/a.rs", ChangeKind::Created)]);

    let types: Vec<u64> = told_changes(&mut received).into_iter().map(|(_, kind)| kind).collect();
    assert_eq!(types, [2, 3, 1]);
    assert!(teller.telling().known.as_ref().is_some_and(|known| known.len() == 1));
}

#[test]
fn a_watch_asked_to_look_while_looking_looks_once_more() {
    let (teller, _received) = teller("*.rs");

    assert!(teller.asked());
    assert!(!teller.asked());
    assert!(!teller.asked());
    assert!(teller.looked(Stamps::new()));
    assert!(!teller.looked(Stamps::new()));

    assert!(teller.asked());
}

#[test]
fn a_stopped_watch_tells_nothing_more() {
    let (teller, mut received) = teller("*.rs");
    teller.looked(stamps(&[("/work/a.rs", 1)]));
    teller.telling().looking = true;
    teller.changed(&[change("/work/a.rs", ChangeKind::Deleted)]);

    teller.telling().stopped = true;
    teller.changed(&[change("/work/b.rs", ChangeKind::Created)]);

    assert!(!teller.looked(Stamps::new()));
    assert!(!teller.asked());
    assert!(told_changes(&mut received).is_empty());
}

/// A teller watching `*.rs` directly in `root` on disk.
fn teller_on_disk(root: &Path) -> (Teller, mpsc::UnboundedReceiver<Message>) {
    let (outgoing, received) = mpsc::unbounded_channel();
    let options = json!({ "watchers": [{ "globPattern": "*.rs" }] });
    let teller = Teller {
        spec: WatchSpec::directory(root),
        patterns: read(root.to_str().expect("a utf-8 path"), options),
        outgoing,
        telling: Mutex::default(),
    };
    (teller, received)
}

#[test]
fn a_stopped_watch_does_not_walk() {
    let root = tempfile::tempdir().expect("tempdir");
    fs::write(root.path().join("a.rs"), "a").expect("write");
    let (teller, _received) = teller_on_disk(root.path());
    teller.telling().stopped = true;

    assert!(!teller.look());

    assert!(teller.telling().known.is_none());
}

#[test]
fn a_look_on_disk_tells_what_changed_since_the_last() {
    let root = tempfile::tempdir().expect("tempdir");
    let path = |name: &str| root.path().join(name);
    for name in ["a.rs", "b.rs", "c.txt"] {
        fs::write(path(name), name).expect("write");
    }
    let (teller, mut received) = teller_on_disk(root.path());
    assert!(!teller.look());

    let file = fs::File::options().write(true).open(path("a.rs")).expect("open");
    file.set_modified(SystemTime::UNIX_EPOCH).expect("restamp");
    fs::remove_file(path("b.rs")).expect("delete");
    fs::write(path("d.rs"), "d").expect("write");
    fs::write(path("e.txt"), "e").expect("write");
    assert!(!teller.look());

    let expected = [
        (uri::from_path(&path("a.rs")), 2),
        (uri::from_path(&path("b.rs")), 3),
        (uri::from_path(&path("d.rs")), 1),
    ];
    assert_eq!(told_changes(&mut received), expected);
}

#[test]
fn a_released_watch_keeps_telling_and_a_dropped_one_stops() {
    let root = tempfile::tempdir().expect("tempdir");
    let (watcher, rescans) = (FileWatcher::new().expect("watcher"), Rescans::start());
    let (outgoing, _received) = mpsc::unbounded_channel();
    let options = options(json!({ "watchers": [{ "globPattern": "*.rs" }] }));
    let one_watch = || {
        let mut watches =
            watch(&watcher, &rescans, root.path(), options.clone(), &outgoing).expect("watched");
        watches.pop().expect("one watch")
    };
    let (released, dropped) = (one_watch(), one_watch());
    let (kept, stopped) = (Arc::clone(&released.teller), Arc::clone(&dropped.teller));

    released.release();
    drop(dropped);

    assert!(!kept.telling().stopped);
    assert!(stopped.telling().stopped);
}

#[test]
fn a_pattern_over_the_whole_filesystem_is_refused() {
    assert!(
        patterns(Path::new("/work"), options(json!({ "watchers": [{ "globPattern": "/**/x" }] })))
            .is_err()
    );
}

#[test]
fn an_unreadable_glob_is_refused() {
    let root = Path::new("/work");

    assert!(patterns(root, options(json!({ "watchers": [{ "globPattern": "[" }] }))).is_err());
}
