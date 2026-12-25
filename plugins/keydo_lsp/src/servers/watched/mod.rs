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
use globset::GlobBuilder;
use globset::GlobMatcher;
use keydo_core::watch::ChangeKind;
use keydo_core::watch::Depth;
use keydo_core::watch::FileChange;
use keydo_core::watch::FileWatcher;
use keydo_core::watch::Watch;
use keydo_core::watch::WatchEvent;
use keydo_core::watch::WatchSpec;
use keydo_stdx::error::with_causes;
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
        ChangeKind::Deleted => WatchKind::Delete,
        _ => WatchKind::Change,
    })
}

/// The `FileChangeType` a server is told `kind` as.
fn file_change_type(kind: ChangeKind) -> FileChangeType {
    match kind {
        ChangeKind::Created => FileChangeType::Created,
        ChangeKind::Deleted => FileChangeType::Deleted,
        _ => FileChangeType::Changed,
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
    let watches = grouped(patterns(root, options)?)
        .into_iter()
        .map(|((base, depth), patterns)| {
            let spec = match depth {
                Depth::Directory => WatchSpec::directory(base),
                Depth::Tree => WatchSpec::tree(base),
            }
            .ignoring(IGNORED)
            .expect("the ignored patterns are valid");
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
            tracing::warn!("watched files cannot be looked at again: {}", with_causes(&err));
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
                    _ => known.insert(change.path.clone(), *stamp),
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
mod tests;
