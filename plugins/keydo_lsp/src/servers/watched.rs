//! The files a server asked to hear about, watched for it.

use std::collections::HashMap;
use std::fs;
use std::mem;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::MutexGuard;
use std::sync::PoisonError;
use std::thread;
use std::time::SystemTime;

use gen_lsp_types::BaseUri;
use gen_lsp_types::DidChangeWatchedFilesNotification;
use gen_lsp_types::DidChangeWatchedFilesParams;
use gen_lsp_types::DidChangeWatchedFilesRegistrationOptions;
use gen_lsp_types::FileChangeType;
use gen_lsp_types::FileEvent;
use gen_lsp_types::GlobPattern;
use gen_lsp_types::Notification;
use gen_lsp_types::RelativePattern;
use gen_lsp_types::Uri;
use gen_lsp_types::WatchKind;
use gen_lsp_types::WorkspaceFolder;
use globset::Glob;
use globset::GlobBuilder;
use globset::GlobMatcher;
use globset::GlobSet;
use globset::GlobSetBuilder;
use keydo_core::watch::ChangeKind;
use keydo_core::watch::Depth;
use keydo_core::watch::FileChange;
use keydo_core::watch::FileWatcher;
use keydo_core::watch::Watch;
use keydo_core::watch::WatchEvent;
use keydo_core::watch::WatchSpec;
use tokio::sync::mpsc;

use crate::wire::jsonrpc::Message;
use crate::wire::uri;

pub(crate) const METHOD: &str = DidChangeWatchedFilesNotification::METHOD.as_str();

/// What VS Code's `files.watcherExclude` leaves unwatched by default: version control internals.
const IGNORED: [&str; 3] = ["**/.git/objects/**", "**/.git/subtree-cache/**", "**/.hg/store/**"];

/// The `WatchKind` bitmask for every kind, which is what a watcher naming none asks for.
const EVERY_KIND: u32 = 0b111;

/// The `WatchKind` bit a server sets to hear about `kind`.
fn watch_kind(kind: ChangeKind) -> u32 {
    u32::from(match kind {
        ChangeKind::Created => WatchKind::Create,
        ChangeKind::Changed => WatchKind::Change,
        ChangeKind::Deleted => WatchKind::Delete,
    })
}

/// The `FileChangeType` a server is told `kind` as.
fn file_change_type(kind: ChangeKind) -> FileChangeType {
    match kind {
        ChangeKind::Created => FileChangeType::Created,
        ChangeKind::Changed => FileChangeType::Changed,
        ChangeKind::Deleted => FileChangeType::Deleted,
    }
}

/// One registered pattern, split into the directory to watch and what to match under it.
#[derive(Debug)]
struct Pattern {
    base: PathBuf,
    depth: Depth,
    glob: GlobMatcher,
    kinds: u32,
}

impl Pattern {
    /// Whether `path` is one this pattern names, whatever happens to it.
    fn names(&self, path: &Path) -> bool {
        path.strip_prefix(&self.base).is_ok_and(|rest| self.glob.is_match(rest))
    }

    /// Whether a change of `kind` at `path`, named under this pattern's base, is asked for.
    fn matches(&self, path: &Path, kind: ChangeKind) -> bool {
        self.kinds & watch_kind(kind) != 0 && self.names(path)
    }
}

/// Reads one registration's patterns; a plain pattern is under `root` unless it is absolute.
fn patterns(
    root: &Path,
    options: DidChangeWatchedFilesRegistrationOptions,
) -> Result<Vec<Pattern>, String> {
    options
        .watchers
        .into_iter()
        .map(|watcher| {
            let (base, pattern) = match watcher.glob_pattern {
                GlobPattern::Pattern(pattern) if pattern.starts_with('/') => {
                    (PathBuf::from("/"), pattern.trim_start_matches('/').to_string())
                }
                GlobPattern::Pattern(pattern) => (root.to_path_buf(), pattern),
                GlobPattern::RelativePattern(RelativePattern { base_uri, pattern }) => {
                    let (BaseUri::Uri(base)
                    | BaseUri::WorkspaceFolder(WorkspaceFolder { uri: base, .. })) = base_uri;
                    let base =
                        uri::to_path(&base.0).ok_or(format!("not a file uri: {}", base.0))?;
                    (base, pattern)
                }
            };
            let (base, rest) = split(base, &pattern);
            if base.parent().is_none() {
                return Err(format!("refusing to watch all of {}", base.display()));
            }
            let glob = GlobBuilder::new(&rest)
                .literal_separator(true)
                .build()
                .map_err(|err| err.to_string())?
                .compile_matcher();
            // One name in one directory needs nothing deeper.
            let depth = if rest.contains('/') || rest.contains("**") {
                Depth::Tree
            } else {
                Depth::Directory
            };
            let kinds = watcher.kind.map_or(EVERY_KIND, u32::from);
            Ok(Pattern { base, depth, glob, kinds })
        })
        .collect()
}

/// Moves the literal directories leading `pattern` onto `base`, so as little as can be is watched.
fn split(mut base: PathBuf, pattern: &str) -> (PathBuf, String) {
    let segments: Vec<&str> = pattern.split('/').filter(|segment| !segment.is_empty()).collect();
    let literal = segments
        .iter()
        .take(segments.len().saturating_sub(1))
        .take_while(|segment| !segment.contains(['*', '?', '[', '{']))
        .count();
    for segment in &segments[..literal] {
        base.push(segment);
    }
    (base, segments[literal..].join("/"))
}

fn ignored() -> GlobSet {
    let mut ignored = GlobSetBuilder::new();
    for pattern in IGNORED {
        ignored.add(Glob::new(pattern).expect("the ignored patterns are valid"));
    }
    ignored.build().expect("the ignored patterns are valid")
}

/// Gathers `patterns` into watches that share no path, so each change is told once.
fn grouped(patterns: Vec<Pattern>) -> HashMap<(PathBuf, Depth), Vec<Pattern>> {
    let mut trees: Vec<PathBuf> = patterns
        .iter()
        .filter(|pattern| pattern.depth == Depth::Tree)
        .map(|pattern| pattern.base.clone())
        .collect();
    // Sorted, every tree directly follows the outermost tree holding it.
    trees.sort();
    trees.dedup_by(|inner, outer| inner.starts_with(outer));
    let mut groups: HashMap<(PathBuf, Depth), Vec<Pattern>> = HashMap::new();
    for pattern in patterns {
        let key = match trees.iter().find(|tree| pattern.base.starts_with(tree)) {
            Some(tree) => (tree.clone(), Depth::Tree),
            None => (pattern.base.clone(), pattern.depth),
        };
        groups.entry(key).or_default().push(pattern);
    }
    groups
}

/// Watches what one registration asks for, telling the server through `outgoing`.
pub(crate) fn watch(
    watcher: &FileWatcher,
    rescans: &Rescans,
    root: &Path,
    options: DidChangeWatchedFilesRegistrationOptions,
    outgoing: &mpsc::UnboundedSender<Message>,
) -> Result<Vec<Watched>, String> {
    let ignored = ignored();
    let watches = grouped(patterns(root, options)?)
        .into_iter()
        .map(|((base, depth), patterns)| {
            let spec = match depth {
                Depth::Directory => WatchSpec::directory(base),
                Depth::Tree => WatchSpec::tree(base),
            }
            .ignoring(ignored.clone());
            let teller = Arc::new(Teller {
                spec: spec.clone(),
                patterns,
                outgoing: outgoing.clone(),
                telling: Mutex::default(),
            });
            // The first look learns what the server already knows is there.
            rescans.request(&teller);
            let (hearing, rescans) = (Arc::clone(&teller), rescans.clone());
            let watch = watcher.watch(spec, move |event| match event {
                // In place only now, so what changed since the first look went unheard.
                WatchEvent::Ready | WatchEvent::Rescan => rescans.request(&hearing),
                WatchEvent::Changed(changes) => hearing.changed(&changes),
            });
            Watched { teller, _watch: watch, stops: true }
        })
        .collect();
    Ok(watches)
}

/// One watch for a registration; the server hears nothing more from it once it is dropped.
pub(crate) struct Watched {
    teller: Arc<Teller>,
    _watch: Watch,
    stops: bool,
}

impl Watched {
    /// Lets go of this watch, which still tells what it hears until the watcher lets go too.
    pub(crate) fn release(mut self) {
        self.teller.telling().retired = true;
        self.stops = false;
    }
}

impl Drop for Watched {
    fn drop(&mut self) {
        if self.stops {
            self.teller.telling().stopped = true;
        }
    }
}

/// Looks again at a session's watches on one thread, each queued at most once at a time.
#[derive(Clone)]
pub(crate) struct Rescans {
    queue: std::sync::mpsc::Sender<Arc<Teller>>,
}

impl Rescans {
    /// Starts the thread that looks, which ends once every handle to it is gone.
    pub(crate) fn start() -> Self {
        let (queue, queued) = std::sync::mpsc::channel::<Arc<Teller>>();
        let started = thread::Builder::new().name("keydo-lsp-rescan".into()).spawn(move || {
            for teller in queued {
                while teller.look() {}
            }
        });
        if let Err(err) = started {
            tracing::warn!("watched files cannot be looked at again: {err}");
        }
        Self { queue }
    }

    /// Has `teller` look again, after the look it is queued for or in if it has one.
    fn request(&self, teller: &Arc<Teller>) {
        if teller.asked() && self.queue.send(Arc::clone(teller)).is_err() {
            teller.telling().looking = false;
        }
    }
}

/// When each file was last changed, by path; `None` where that could not be read.
type Stamps = HashMap<PathBuf, Option<SystemTime>>;

fn stamp(path: &Path) -> Option<SystemTime> {
    fs::metadata(path).and_then(|metadata| metadata.modified()).ok()
}

/// Tells the server what one watch hears, in the order it happened on disk.
struct Teller {
    spec: WatchSpec,
    patterns: Vec<Pattern>,
    outgoing: mpsc::UnboundedSender<Message>,
    telling: Mutex<Telling>,
}

#[derive(Default)]
struct Telling {
    /// The files the server knows are there; `None` until the first look.
    known: Option<Stamps>,
    /// Queued to look, or looking.
    looking: bool,
    /// Asked again while looking, so it looks once more when done.
    again: bool,
    /// Changes heard while looking, told after what the look found so it cannot undo them.
    held: Vec<(FileChange, Option<SystemTime>)>,
    /// Replaced by a registration of the same id: it tells what it hears but looks no more.
    retired: bool,
    stopped: bool,
}

impl Teller {
    fn telling(&self) -> MutexGuard<'_, Telling> {
        self.telling.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn names(&self, path: &Path) -> bool {
        self.patterns.iter().any(|pattern| pattern.names(path))
    }

    fn changed(&self, changes: &[FileChange]) {
        let named: Vec<(FileChange, Option<SystemTime>)> = changes
            .iter()
            .filter(|change| self.names(&change.path))
            .map(|change| {
                let stamp = (change.kind != ChangeKind::Deleted).then(|| stamp(&change.path));
                (change.clone(), stamp.flatten())
            })
            .collect();
        if named.is_empty() {
            return;
        }
        let mut telling = self.telling();
        if telling.stopped {
            return;
        }
        if telling.looking {
            telling.held.extend(named);
        } else {
            self.tell(&mut telling, named);
        }
    }

    /// Tells the server `changes`, keeping what it knows in step.
    fn tell(&self, telling: &mut Telling, changes: Vec<(FileChange, Option<SystemTime>)>) {
        if let Some(known) = &mut telling.known {
            for (change, stamp) in &changes {
                match change.kind {
                    ChangeKind::Deleted => known.remove(&change.path),
                    ChangeKind::Created | ChangeKind::Changed => {
                        known.insert(change.path.clone(), *stamp)
                    }
                };
            }
        }
        let changes: Vec<FileChange> = changes.into_iter().map(|(change, _)| change).collect();
        if let Some(message) = told(&self.patterns, &changes) {
            let _ = self.outgoing.send(message);
        }
    }

    /// Marks this to look, returning whether it needs queueing for that.
    fn asked(&self) -> bool {
        let mut telling = self.telling();
        if telling.stopped {
            return false;
        }
        if telling.looking {
            telling.again = true;
            return false;
        }
        telling.looking = true;
        true
    }

    /// Looks at everything the watch covers, returning whether to look again.
    fn look(&self) -> bool {
        let first = {
            let mut telling = self.telling();
            if telling.stopped {
                return false;
            }
            if telling.retired {
                telling.looking = false;
                let held = mem::take(&mut telling.held);
                self.tell(&mut telling, held);
                return false;
            }
            telling.known.is_none()
        };
        if !first {
            let root = self.spec.root().display();
            tracing::debug!(%root, "watched file changes went unheard; looking again");
        }
        let found: Stamps = self
            .spec
            .walk()
            .into_iter()
            .filter(|path| self.names(path))
            .map(|path| {
                let stamp = stamp(&path);
                (path, stamp)
            })
            .collect();
        self.looked(found)
    }

    /// Tells how `found` differs from what the server knows, then what was heard meanwhile.
    fn looked(&self, found: Stamps) -> bool {
        // Taken out so the diff runs unlocked: what is heard meanwhile is only held.
        let known = self.telling().known.take();
        let told = known.and_then(|known| told(&self.patterns, &differences(&known, &found)));
        let mut telling = self.telling();
        if telling.stopped {
            return false;
        }
        if let Some(message) = told {
            let _ = self.outgoing.send(message);
        }
        telling.known = Some(found);
        let held = mem::take(&mut telling.held);
        self.tell(&mut telling, held);
        telling.looking = mem::take(&mut telling.again);
        telling.looking
    }
}

/// What changed between the files `known` and those `found`, in path order.
fn differences(known: &Stamps, found: &Stamps) -> Vec<FileChange> {
    let deleted = known
        .keys()
        .filter(|path| !found.contains_key(*path))
        .map(|path| FileChange { path: path.clone(), kind: ChangeKind::Deleted });
    let found = found.iter().filter_map(|(path, stamp)| {
        let kind = match known.get(path) {
            None => ChangeKind::Created,
            Some(was) if was != stamp => ChangeKind::Changed,
            Some(_) => return None,
        };
        Some(FileChange { path: path.clone(), kind })
    });
    let mut differences: Vec<FileChange> = deleted.chain(found).collect();
    differences.sort_by(|left, right| left.path.cmp(&right.path));
    differences
}

/// The notification telling a server which of `changes` its `patterns` ask for, if any do.
fn told(patterns: &[Pattern], changes: &[FileChange]) -> Option<Message> {
    let changes: Vec<FileEvent> = changes
        .iter()
        .filter(|change| patterns.iter().any(|pattern| pattern.matches(&change.path, change.kind)))
        .map(|change| FileEvent {
            uri: Uri(uri::from_path(&change.path)),
            kind: file_change_type(change.kind),
        })
        .collect();
    (!changes.is_empty()).then(|| {
        Message::tell::<DidChangeWatchedFilesNotification>(DidChangeWatchedFilesParams { changes })
    })
}

#[cfg(test)]
mod tests {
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
        let patterns =
            read("/work", json!({ "watchers": [{ "globPattern": "/other/src/**/*.go" }] }));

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

        let types: Vec<u64> =
            told_changes(&mut received).into_iter().map(|(_, kind)| kind).collect();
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
            let mut watches = watch(&watcher, &rescans, root.path(), options.clone(), &outgoing)
                .expect("watched");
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
            patterns(
                Path::new("/work"),
                options(json!({ "watchers": [{ "globPattern": "/**/x" }] }))
            )
            .is_err()
        );
    }

    #[test]
    fn an_unreadable_glob_is_refused() {
        let root = Path::new("/work");

        assert!(patterns(root, options(json!({ "watchers": [{ "globPattern": "[" }] }))).is_err());
    }
}
