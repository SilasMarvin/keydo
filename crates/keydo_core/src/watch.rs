//! Watches directories on disk for whoever asks, from one thread.

use std::collections::HashMap;
use std::collections::HashSet;
use std::fs;
use std::io;
use std::mem;
use std::ops::ControlFlow;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering;
use std::sync::mpsc;
use std::sync::mpsc::Receiver;
use std::sync::mpsc::RecvTimeoutError;
use std::sync::mpsc::Sender;
use std::thread;
use std::time::Duration;
use std::time::Instant;
use std::time::SystemTime;

use globset::Glob;
use globset::GlobSet;
use globset::GlobSetBuilder;
use keydo_stdx::error::with_causes;
use notify::Config;
use notify::ErrorKind;
use notify::Event;
use notify::EventKind;
use notify::PollWatcher;
use notify::RecommendedWatcher;
use notify::RecursiveMode;
use notify::Watcher;
use notify::WatcherKind;
use notify::event::AccessKind;
use notify::event::AccessMode;
use notify::event::ModifyKind;
use notify::event::RenameMode;
use walkdir::DirEntry;
use walkdir::WalkDir;

/// How long changes must stop arriving before a batch goes out, so one save is one batch.
const SETTLE: Duration = Duration::from_millis(100);

/// The longest a batch waits for changes to stop, so a file written without pause is still heard.
const LONGEST: Duration = Duration::from_secs(1);

/// How often each watched root is looked at for having gone, moved or come back.
const RECHECK: Duration = Duration::from_millis(500);

/// How often the polling fallback looks at the directories it watches.
const POLL_INTERVAL: Duration = Duration::from_secs(2);

/// How far under its root a watch reaches.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Depth {
    /// The root's own entries.
    Directory,
    /// Everything under the root, however deep.
    Tree,
}

/// A glob pattern that does not parse.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InvalidGlobError {
    source: globset::Error,
}

impl std::fmt::Display for InvalidGlobError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Globset's own text names the pattern.
        f.write_str("Invalid glob")
    }
}

impl std::error::Error for InvalidGlobError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.source)
    }
}

/// What a watch covers: a root, how far under it, and what to leave out.
#[derive(Debug, Clone)]
pub struct WatchSpec {
    root: PathBuf,
    depth: Depth,
    ignored: GlobSet,
}

impl WatchSpec {
    /// The entries of the directory `root`.
    pub fn directory(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into(), depth: Depth::Directory, ignored: GlobSet::empty() }
    }

    /// Everything under the directory `root`, however deep.
    pub fn tree(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into(), depth: Depth::Tree, ignored: GlobSet::empty() }
    }

    /// Leaves out the paths any of the glob `patterns` matches relative to the root, and
    /// everything under them.
    pub fn ignoring<P: AsRef<str>>(
        self,
        patterns: impl IntoIterator<Item = P>,
    ) -> Result<Self, InvalidGlobError> {
        let patterns: Vec<String> = patterns.into_iter().map(|p| p.as_ref().to_string()).collect();
        let invalid = |source: globset::Error| InvalidGlobError { source };
        let mut ignored = GlobSetBuilder::new();
        for pattern in &patterns {
            ignored.add(Glob::new(pattern).map_err(invalid)?);
        }
        let ignored = ignored.build().map_err(invalid)?;
        Ok(Self { ignored, ..self })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn depth(&self) -> Depth {
        self.depth
    }

    /// Whether `path`, named under the root, is one this spec covers.
    pub fn covers(&self, path: &Path) -> bool {
        let Ok(rest) = path.strip_prefix(&self.root) else { return false };
        let reached = match self.depth {
            Depth::Directory => rest.components().count() == 1,
            Depth::Tree => rest.components().next().is_some(),
        };
        reached && !rest.ancestors().any(|above| self.ignored.is_match(above))
    }

    /// Every path this spec covers on disk now.
    pub fn walk(&self) -> Vec<PathBuf> {
        walk(&self.root, self.depth == Depth::Tree, |path| self.covers(path))
    }
}

/// What happened at a path.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ChangeKind {
    Created,
    /// Written to, or its metadata changed.
    Changed,
    Deleted,
}

/// A path that changed, and how.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct FileChange {
    pub path: PathBuf,
    pub kind: ChangeKind,
}

/// What a watch hears.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WatchEvent {
    /// The watch is in place: every change from here on is heard.
    Ready,
    Changed(Vec<FileChange>),
    /// Changes may have gone unheard, so everything the watch covers should be looked at again.
    Rescan,
}

type OnEvent = Box<dyn FnMut(WatchEvent) + Send>;

/// Watches directories for whoever asks; handlers run on its one thread and must not block.
#[derive(Debug, Clone)]
pub struct FileWatcher {
    shared: Arc<Shared>,
}

#[derive(Debug)]
struct Shared {
    commands: Sender<Command>,
    next_id: AtomicU64,
}

impl Drop for Shared {
    fn drop(&mut self) {
        let _ = self.commands.send(Command::Stop);
    }
}

impl FileWatcher {
    /// Fails when the watcher's thread cannot start.
    pub fn new() -> io::Result<Self> {
        let (commands, received) = mpsc::channel();
        let watching = Watching::new(commands.clone());
        thread::Builder::new().name("keydo-watch".into()).spawn(move || watching.run(received))?;
        Ok(Self { shared: Arc::new(Shared { commands, next_id: AtomicU64::new(0) }) })
    }

    /// Watches what `spec` covers until the [`Watch`] drops, naming paths under its root as given.
    pub fn watch(
        &self,
        spec: WatchSpec,
        on_event: impl FnMut(WatchEvent) + Send + 'static,
    ) -> Watch {
        let id = WatchId(self.shared.next_id.fetch_add(1, Ordering::Relaxed));
        let commands = self.shared.commands.clone();
        let _ = commands.send(Command::Watch { id, spec, on_event: Box::new(on_event) });
        Watch { id, commands }
    }
}

/// Watching what one [`FileWatcher::watch`] asked for; dropping it stops.
#[must_use = "dropping a watch stops it"]
#[derive(Debug)]
pub struct Watch {
    id: WatchId,
    commands: Sender<Command>,
}

impl Drop for Watch {
    fn drop(&mut self) {
        let _ = self.commands.send(Command::Unwatch(self.id));
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct WatchId(u64);

enum Command {
    Watch {
        id: WatchId,
        spec: WatchSpec,
        on_event: OnEvent,
    },
    Unwatch(WatchId),
    /// What a backend heard, and when.
    Heard(notify::Result<Event>, SystemTime),
    Stop,
}

/// A backend handler that hands what it hears to the watcher's thread.
fn forward(commands: &Sender<Command>) -> impl FnMut(notify::Result<Event>) + Send + 'static {
    let commands = commands.clone();
    move |heard| {
        let _ = commands.send(Command::Heard(heard, SystemTime::now()));
    }
}

struct Registration {
    spec: WatchSpec,
    /// Where the spec's root resolves on disk, while it is a directory there.
    root: Option<PathBuf>,
    /// A file born before this is reported changed, never created.
    since: SystemTime,
    on_event: OnEvent,
}

impl Registration {
    /// `path` named under the root as asked, if this watch covers it.
    fn covered(&self, path: &Path) -> Option<PathBuf> {
        let rest = path.strip_prefix(self.root.as_deref()?).ok()?;
        let asked = self.spec.root.join(rest);
        self.spec.covers(&asked).then_some(asked)
    }

    /// A change heard on disk as this watch reports it, if it covers it.
    fn hear(&self, heard: &Heard) -> Option<FileChange> {
        let path = self.covered(&heard.change.path)?;
        let kind = match heard.born {
            Some(born) if heard.change.kind == ChangeKind::Created && born < self.since => {
                ChangeKind::Changed
            }
            _ => heard.change.kind,
        };
        Some(FileChange { path, kind })
    }

    /// Whether changes lost at `lost`, or everywhere for `None`, may be this watch's.
    fn lost(&self, lost: Option<&Path>) -> bool {
        match (lost, self.root.as_deref()) {
            (None, _) => true,
            (Some(lost), Some(root)) => lost.starts_with(root) || root.starts_with(lost),
            (Some(_), None) => false,
        }
    }
}

/// What `asked` resolves to on disk, while it is a directory.
fn resolve(asked: &Path) -> Option<PathBuf> {
    fs::canonicalize(asked).ok().filter(|root| root.is_dir())
}

/// The roots to watch, each as deep as needed, none inside a tree unless that tree is `open`.
fn wanted<'a>(
    roots: impl IntoIterator<Item = (&'a Path, Depth)>,
    open: &HashSet<PathBuf>,
) -> HashMap<PathBuf, Depth> {
    let mut wanted: HashMap<PathBuf, Depth> = HashMap::new();
    for (root, depth) in roots {
        let held = wanted.entry(root.to_path_buf()).or_insert(depth);
        if depth == Depth::Tree {
            *held = Depth::Tree;
        }
    }
    let trees: Vec<PathBuf> = wanted
        .iter()
        .filter(|(root, depth)| **depth == Depth::Tree && !open.contains(*root))
        .map(|(root, _)| root.clone())
        .collect();
    wanted.retain(|root, _| !trees.iter().any(|tree| root != tree && root.starts_with(tree)));
    wanted
}

/// Everything under `dir` that `keep` keeps, through the directories it keeps when `deep`.
fn walk(dir: &Path, deep: bool, keep: impl Fn(&Path) -> bool) -> Vec<PathBuf> {
    let walker = WalkDir::new(dir).min_depth(1).max_depth(if deep { usize::MAX } else { 1 });
    walker
        .into_iter()
        .filter_entry(|entry| keep(entry.path()))
        .filter_map(Result::ok)
        .map(DirEntry::into_path)
        .collect()
}

/// Whether `path` is a directory itself, not a link to one.
fn is_dir(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|metadata| metadata.is_dir())
}

/// Everything the watcher's thread owns.
struct Watching {
    backends: Backends,
    registrations: HashMap<WatchId, Registration>,
    batch: Batch,
    /// When the roots are next looked at, while there are any.
    recheck_at: Option<Instant>,
    /// The watches changed since the backends were last brought in line with them.
    rewatch_due: bool,
    /// Watches whose root is there, each with what to tell it once a backend covers that root.
    unready: Vec<(WatchId, WatchEvent)>,
    /// Backend roots the watch limit already cut short, so they are told once.
    limited: HashSet<PathBuf>,
    /// FSEvents repeats a file's creation in later changes to it, so birth times decide.
    by_birth: bool,
}

impl Watching {
    fn new(commands: Sender<Command>) -> Self {
        Self {
            backends: Backends::new(commands),
            registrations: HashMap::new(),
            batch: Batch::default(),
            recheck_at: None,
            rewatch_due: false,
            unready: Vec::new(),
            limited: HashSet::new(),
            by_birth: RecommendedWatcher::kind() == WatcherKind::Fsevent,
        }
    }

    fn run(mut self, received: Receiver<Command>) {
        loop {
            let wake = [self.batch.due(), self.recheck_at].into_iter().flatten().min();
            let first = match wake {
                Some(at) => {
                    match received.recv_timeout(at.saturating_duration_since(Instant::now())) {
                        Ok(command) => Some(command),
                        Err(RecvTimeoutError::Timeout) => None,
                        Err(RecvTimeoutError::Disconnected) => return,
                    }
                }
                None => match received.recv() {
                    Ok(command) => Some(command),
                    Err(_) => return,
                },
            };
            // Everything queued is taken together, so a burst of watches changes the backends once.
            for command in first.into_iter().chain(received.try_iter()) {
                if self.handle(command).is_break() {
                    return;
                }
            }
            if mem::take(&mut self.rewatch_due) {
                self.rewatch(&HashSet::new());
            }
            let now = Instant::now();
            if self.batch.due().is_some_and(|due| due <= now) {
                self.deliver();
            }
            if self.recheck_at.is_some_and(|at| at <= now) {
                self.recheck(&HashSet::new());
            }
            self.tell_ready();
        }
    }

    fn handle(&mut self, command: Command) -> ControlFlow<()> {
        match command {
            Command::Watch { id, spec, on_event } => {
                let root = resolve(&spec.root);
                if root.is_some() {
                    self.unready.push((id, WatchEvent::Ready));
                }
                let since = SystemTime::now();
                self.registrations.insert(id, Registration { spec, root, since, on_event });
                self.rewatch_due = true;
                self.recheck_at.get_or_insert_with(|| Instant::now() + RECHECK);
            }
            Command::Unwatch(id) => {
                self.registrations.remove(&id);
                self.rewatch_due = true;
                if self.registrations.is_empty() {
                    self.recheck_at = None;
                }
            }
            Command::Heard(Ok(event), at) => self.batch.hear(event, Instant::now(), at),
            Command::Heard(Err(err), _) if matches!(err.kind, ErrorKind::MaxFilesWatch) => {
                self.limit_reached(&err.paths);
            }
            Command::Heard(Err(err), _) => {
                tracing::warn!("Could not hear a file change: {}", with_causes(&err))
            }
            Command::Stop => return ControlFlow::Break(()),
        }
        ControlFlow::Continue(())
    }

    /// Tells each watch waiting on a backend what it waits to hear, once one covers its root.
    fn tell_ready(&mut self) {
        let mut waiting = mem::take(&mut self.unready);
        waiting.retain(|(id, event)| {
            let Some(registration) = self.registrations.get_mut(id) else { return false };
            let covered = registration
                .root
                .as_deref()
                .is_some_and(|root| self.backends.covers(root, registration.spec.depth));
            if covered {
                (registration.on_event)(event.clone());
            }
            !covered
        });
        self.unready = waiting;
    }

    /// Hands each watch what changed under it since the last batch.
    fn deliver(&mut self) {
        let Batch { mut heard, lost, began, .. } = mem::take(&mut self.batch);
        // A root under something deleted or moved may be back already, under a dead backend watch.
        let removed: Vec<&PathBuf> =
            heard.iter().filter(|(_, seen)| seen.removed).map(|(path, _)| path).collect();
        let touched: HashSet<PathBuf> = self
            .backends
            .roots()
            .filter(|root| removed.iter().any(|path| root.starts_with(path)))
            .cloned()
            .collect();
        heard.retain(|path, _| self.wants(path));
        let creations = if self.by_birth {
            Creations::ByBirth { began: began.unwrap_or_else(SystemTime::now) }
        } else {
            Creations::Trusted
        };
        for path in self.new_contents(&heard, creations) {
            heard.entry(path).or_default().walked = true;
        }
        let heard: Vec<Heard> =
            heard.into_iter().map(|(path, seen)| Heard::of(path, seen, creations)).collect();
        for (id, registration) in &mut self.registrations {
            if lost.iter().any(|lost| registration.lost(lost.as_deref())) {
                // Told with the other rescans, after `Ready` and once.
                if !self.unready.iter().any(|(waiting, _)| waiting == id) {
                    self.unready.push((*id, WatchEvent::Rescan));
                }
                continue;
            }
            let changes: Vec<FileChange> =
                heard.iter().filter_map(|heard| registration.hear(heard)).collect();
            if !changes.is_empty() {
                (registration.on_event)(WatchEvent::Changed(changes));
            }
        }
        if !touched.is_empty() {
            self.recheck(&touched);
        }
    }

    /// What is inside the directories created in `heard`, put there before a backend reached them.
    fn new_contents(&self, heard: &HashMap<PathBuf, Seen>, creations: Creations) -> Vec<PathBuf> {
        let mut new_dirs: Vec<&PathBuf> = heard
            .iter()
            .filter(|(path, seen)| {
                is_dir(path)
                    && Heard::of(path.to_path_buf(), **seen, creations).change.kind
                        == ChangeKind::Created
            })
            .map(|(path, _)| path)
            .collect();
        new_dirs.sort();
        // Sorted, a directory's descendants follow it, so each tree is walked once from its top.
        let mut tops: Vec<&PathBuf> = Vec::new();
        for dir in new_dirs {
            if tops.last().is_none_or(|top| !dir.starts_with(top)) {
                tops.push(dir);
            }
        }
        tops.into_iter().flat_map(|dir| walk(dir, true, |path| self.wants(path))).collect()
    }

    /// Whether any watch covers `path`, a path on disk.
    fn wants(&self, path: &Path) -> bool {
        self.registrations.values().any(|registration| registration.covered(path).is_some())
    }

    /// Re-resolves every root and re-watches what moved; a watch whose root moved looks again.
    fn recheck(&mut self, again: &HashSet<PathBuf>) {
        self.recheck_at = Some(Instant::now() + RECHECK);
        let mut moved = false;
        let mut lost = Vec::new();
        for (id, registration) in &mut self.registrations {
            let now = resolve(&registration.spec.root);
            let redone = registration
                .root
                .as_ref()
                .is_some_and(|root| again.iter().any(|again| root.starts_with(again)));
            if now != registration.root || (redone && now.is_some()) {
                let waiting = self.unready.iter().any(|(unready, _)| unready == id);
                // Told once the new root is watched, so nothing between is missed.
                match &now {
                    Some(_) if !waiting => self.unready.push((*id, WatchEvent::Rescan)),
                    None if !waiting => lost.push(*id),
                    Some(_) | None => {}
                }
                registration.root = now;
                moved = true;
            }
        }
        // A root that vanished between resolving and watching is tried again.
        if !moved && !self.backends.lacks(&self.wanted(&self.open_trees())) {
            return;
        }
        self.rewatch(again);
        for id in lost {
            if let Some(registration) = self.registrations.get_mut(&id) {
                (registration.on_event)(WatchEvent::Rescan);
            }
        }
    }

    fn wanted(&self, open: &HashSet<PathBuf>) -> HashMap<PathBuf, Depth> {
        let roots = self.registrations.values().filter_map(|registration| {
            Some((registration.root.as_deref()?, registration.spec.depth))
        });
        wanted(roots, open)
    }

    /// The trees whose backend does not reach everything under them, refused or cut short.
    fn open_trees(&self) -> HashSet<PathBuf> {
        self.backends.refused_trees().chain(self.limited.iter().cloned()).collect()
    }

    /// Brings the backends in line with what the watches need, watching `again` anew.
    fn rewatch(&mut self, again: &HashSet<PathBuf>) {
        let mut again = again.clone();
        let mut open = self.open_trees();
        // A tree found open on the way is not leaned on for the roots under it.
        loop {
            let applied = self.backends.apply(self.wanted(&open), &again);
            self.limited.retain(|root| !applied.removed.contains(root));
            if !applied.limited.is_empty() {
                self.limit_reached(&applied.limited);
            }
            self.look_again(&applied);
            let now_open = self.open_trees();
            if now_open == open {
                return;
            }
            open = now_open;
            again.clear();
        }
    }

    /// Queues a rescan for each watch under a dropped or restarted backend watch.
    fn look_again(&mut self, applied: &Applied) {
        for (id, registration) in &self.registrations {
            let Some(root) = registration.root.as_deref() else { continue };
            let reached = applied.dropped.iter().any(|(dropped, depth)| {
                root == dropped || (*depth == Depth::Tree && root.starts_with(dropped))
            }) || applied.restarted.iter().any(|restarted| restarted == root);
            let waiting = self.unready.iter().any(|(unready, _)| unready == id);
            if reached && !waiting {
                self.unready.push((*id, WatchEvent::Rescan));
            }
        }
    }

    /// Tells the watches under the native trees holding `paths` they no longer hear everything.
    fn limit_reached(&mut self, paths: &[PathBuf]) {
        let cut: Vec<PathBuf> = self
            .backends
            .native_trees()
            .filter(|root| paths.is_empty() || paths.iter().any(|path| path.starts_with(root)))
            .filter(|root| !self.limited.contains(*root))
            .cloned()
            .collect();
        if cut.is_empty() {
            return;
        }
        tracing::warn!(
            roots = ?cut,
            "the file watch limit is reached; on Linux, raise fs.inotify.max_user_watches"
        );
        self.limited.extend(cut.iter().cloned());
        self.batch.lose(cut, Instant::now());
    }
}

/// How a backend's word that a file was created is taken.
#[derive(Debug, Clone, Copy)]
enum Creations {
    Trusted,
    /// Only for a file born since shortly before the batch `began`.
    ByBirth {
        began: SystemTime,
    },
}

/// What happened at a path on disk, and when the file was born where that decides creations.
#[derive(Debug, PartialEq, Eq)]
struct Heard {
    change: FileChange,
    born: Option<SystemTime>,
}

impl Heard {
    fn of(path: PathBuf, seen: Seen, creations: Creations) -> Self {
        let Ok(metadata) = fs::symlink_metadata(&path) else {
            return Self { change: FileChange { path, kind: ChangeKind::Deleted }, born: None };
        };
        let (created, born) = match creations {
            Creations::Trusted => (seen.created || seen.walked, None),
            // Moved in or found in a new directory, a file is new here whenever it was born.
            Creations::ByBirth { .. } if seen.walked || (seen.renamed && !seen.written) => {
                (true, None)
            }
            Creations::ByBirth { began } => {
                let born = metadata.created().ok();
                (seen.created && born.is_none_or(|born| born + LONGEST >= began), born)
            }
        };
        let kind = if created { ChangeKind::Created } else { ChangeKind::Changed };
        Self { change: FileChange { path, kind }, born }
    }
}

/// Whether `err` says the path to watch was not there.
fn vanished(err: &notify::Error) -> bool {
    match &err.kind {
        ErrorKind::PathNotFound => true,
        ErrorKind::Io(io) => io.kind() == io::ErrorKind::NotFound,
        _ => false,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Via {
    Native,
    Polling,
    /// Refused by every backend; not tried again until it is wanted anew.
    Refused,
}

/// The notify backends, and what each has been asked to watch.
struct Backends {
    /// Where the backends send what they hear.
    commands: Sender<Command>,
    native: Native,
    /// Started for the directories the native backend cannot take.
    polling: Option<PollWatcher>,
    watched: HashMap<PathBuf, (Depth, Via)>,
}

enum Native {
    Unstarted,
    Running {
        /// Every root that has no backend of its own.
        shared: RecommendedWatcher,
        /// On FSEvents, a backend per tree: a stream loses what it hears while it restarts.
        trees: Option<HashMap<PathBuf, RecommendedWatcher>>,
    },
    Unavailable,
}

/// What one change to the backends did.
#[derive(Default)]
struct Applied {
    /// Trees the watch limit cut short, watched as far as it allowed.
    limited: Vec<PathBuf>,
    /// Roots no longer watched, or watched anew.
    removed: Vec<PathBuf>,
    /// Native watches taken down and how deep each reached; what they would have heard is lost.
    dropped: Vec<(PathBuf, Depth)>,
    /// Directory roots on a shared backend that restarted, missing what happened meanwhile.
    restarted: Vec<PathBuf>,
}

/// What one change to the native backends did with the roots it was asked to add.
#[derive(Default)]
struct Added {
    taken: Vec<(PathBuf, Depth)>,
    refused: Vec<(PathBuf, Depth)>,
    limited: Vec<PathBuf>,
    /// Trees given up on, whose partial watches went with those of every root under them.
    cleaned: Vec<PathBuf>,
}

impl Added {
    /// Sorts `root` by how watching it went, returning whether it is watched.
    fn add(&mut self, root: PathBuf, depth: Depth, result: notify::Result<()>) -> bool {
        let Err(err) = result else {
            self.taken.push((root, depth));
            return true;
        };
        if depth == Depth::Tree && matches!(err.kind, ErrorKind::MaxFilesWatch) {
            tracing::debug!(?root, "partly watched: {}", with_causes(&err));
            self.limited.push(root.clone());
            self.taken.push((root, depth));
            return true;
        }
        // A tree whose subdirectory went mid-walk is tried again with the roots' next recheck.
        if vanished(&err) && (depth == Depth::Tree || !root.exists()) {
            tracing::debug!(?root, "not watched yet: {}", with_causes(&err));
        } else if depth == Depth::Tree {
            tracing::warn!("Could not watch {root:?}: {}", with_causes(&err));
            self.refused.push((root, depth));
        } else {
            tracing::debug!(?root, "not watched natively: {}", with_causes(&err));
            self.refused.push((root, depth));
        }
        false
    }
}

fn mode(depth: Depth) -> RecursiveMode {
    match depth {
        Depth::Directory => RecursiveMode::NonRecursive,
        Depth::Tree => RecursiveMode::Recursive,
    }
}

/// Whether the native backend keeps one watch per directory for every root reaching it, as inotify.
fn shares_directories() -> bool {
    RecommendedWatcher::kind() == WatcherKind::Inotify
}

/// Whether a native tree in `watched` other than `root` reaches it.
fn sheltered(root: &Path, watched: &HashMap<PathBuf, (Depth, Via)>) -> bool {
    watched.iter().any(|(tree, (depth, via))| {
        *depth == Depth::Tree && *via == Via::Native && tree != root && root.starts_with(tree)
    })
}

/// The watched roots to take down, and where trees `share` watches, every native root under them.
fn going(
    watched: &HashMap<PathBuf, (Depth, Via)>,
    wanted: &HashMap<PathBuf, Depth>,
    again: &HashSet<PathBuf>,
    share: bool,
) -> HashMap<PathBuf, (Depth, Via)> {
    let mut going: HashMap<PathBuf, (Depth, Via)> = watched
        .iter()
        .filter(|(root, (depth, _))| wanted.get(*root) != Some(depth) || again.contains(*root))
        .map(|(root, held)| (root.clone(), *held))
        .collect();
    if !share {
        return going;
    }
    let staying: HashMap<PathBuf, (Depth, Via)> = watched
        .iter()
        .filter(|(root, _)| !going.contains_key(*root))
        .map(|(root, held)| (root.clone(), *held))
        .collect();
    let unwatched: Vec<PathBuf> = going
        .iter()
        .filter(|(root, (depth, via))| {
            *depth == Depth::Tree && *via == Via::Native && !sheltered(root, &staying)
        })
        .map(|(root, _)| root.clone())
        .collect();
    let under = staying.into_iter().filter(|(root, (_, via))| {
        *via == Via::Native && unwatched.iter().any(|tree| root != tree && root.starts_with(tree))
    });
    going.extend(under);
    going
}

impl Backends {
    fn new(commands: Sender<Command>) -> Self {
        Self { commands, native: Native::Unstarted, polling: None, watched: HashMap::new() }
    }

    fn roots(&self) -> impl Iterator<Item = &PathBuf> {
        self.watched.keys()
    }

    fn native_trees(&self) -> impl Iterator<Item = &PathBuf> {
        self.watched
            .iter()
            .filter(|(_, (depth, via))| *depth == Depth::Tree && *via == Via::Native)
            .map(|(root, _)| root)
    }

    fn refused_trees(&self) -> impl Iterator<Item = PathBuf> + '_ {
        self.watched
            .iter()
            .filter(|(_, (depth, via))| *depth == Depth::Tree && *via == Via::Refused)
            .map(|(root, _)| root.clone())
    }

    /// Whether a backend watch that is not refused covers `root` to `depth`.
    fn covers(&self, root: &Path, depth: Depth) -> bool {
        self.watched.iter().any(|(watched, (watched_depth, via))| {
            let deep_enough = *watched_depth == depth || *watched_depth == Depth::Tree;
            let above = *watched_depth == Depth::Tree && root.starts_with(watched);
            *via != Via::Refused && ((watched == root && deep_enough) || above)
        })
    }

    /// Whether any root in `wanted` has no backend watch, refused or not.
    fn lacks(&self, wanted: &HashMap<PathBuf, Depth>) -> bool {
        wanted.keys().any(|root| !self.watched.contains_key(root))
    }

    /// Watches exactly `wanted`, and `again` anew.
    fn apply(&mut self, wanted: HashMap<PathBuf, Depth>, again: &HashSet<PathBuf>) -> Applied {
        let share = shares_directories();
        let gone = going(&self.watched, &wanted, again, share);
        for root in gone.keys() {
            self.watched.remove(root);
        }
        let mut added: Vec<(PathBuf, Depth)> =
            wanted.into_iter().filter(|(root, _)| !self.watched.contains_key(root)).collect();
        // Deepest first: a tree added after the roots under it keeps reaching through them.
        added.sort_by(|(left, _), (right, _)| right.cmp(left));
        if let Some(polling) = &mut self.polling {
            for (root, (_, via)) in &gone {
                if *via == Via::Polling
                    && let Err(err) = polling.unwatch(root)
                {
                    tracing::debug!(?root, "unwatching: {}", with_causes(&err));
                }
            }
        }
        let natively_gone: Vec<(PathBuf, Depth)> = gone
            .iter()
            .filter(|(root, (_, via))| {
                *via == Via::Native && !(share && sheltered(root, &self.watched))
            })
            .map(|(root, (depth, _))| (root.clone(), *depth))
            .collect();
        let (Added { taken, refused, limited, cleaned }, shared_restarted) =
            self.change_natively(&natively_gone, added);
        self.watched.extend(taken.into_iter().map(|(root, depth)| (root, (depth, Via::Native))));
        for (root, depth) in refused {
            match depth {
                Depth::Directory => self.add_polled(root),
                Depth::Tree => {
                    self.watched.insert(root, (depth, Via::Refused));
                }
            }
        }
        let lost_with: Vec<(PathBuf, Depth)> = self
            .watched
            .iter()
            .filter(|(root, (_, via))| {
                *via == Via::Native
                    && cleaned.iter().any(|tree| *root != tree && root.starts_with(tree))
            })
            .map(|(root, (depth, _))| (root.clone(), *depth))
            .collect();
        for (root, _) in &lost_with {
            self.watched.remove(root);
        }
        let restarted = if shared_restarted {
            self.watched
                .iter()
                .filter(|(_, (depth, via))| *depth == Depth::Directory && *via == Via::Native)
                .map(|(root, _)| root.clone())
                .collect()
        } else {
            Vec::new()
        };
        let removed =
            gone.into_keys().chain(lost_with.iter().map(|(root, _)| root.clone())).collect();
        let dropped = natively_gone.into_iter().chain(lost_with).collect();
        Applied { limited, removed, dropped, restarted }
    }

    /// Swaps `gone` for `added` natively, returning whether the shared backend restarted.
    fn change_natively(
        &mut self,
        gone: &[(PathBuf, Depth)],
        added: Vec<(PathBuf, Depth)>,
    ) -> (Added, bool) {
        let mut outcome = Added::default();
        if gone.is_empty() && added.is_empty() {
            return (outcome, false);
        }
        if matches!(self.native, Native::Unstarted) {
            self.native = match RecommendedWatcher::new(forward(&self.commands), Config::default())
            {
                Ok(shared) => {
                    let by_tree = RecommendedWatcher::kind() == WatcherKind::Fsevent;
                    Native::Running { shared, trees: by_tree.then(HashMap::new) }
                }
                Err(err) => {
                    tracing::warn!("Could not start native file watching: {}", with_causes(&err));
                    Native::Unavailable
                }
            };
        }
        let Self { commands, native, watched, .. } = self;
        let Native::Running { shared, trees } = native else {
            outcome.refused = added;
            return (outcome, false);
        };
        let by_tree = trees.is_some();
        let on_shared = |depth: Depth| depth == Depth::Directory || !by_tree;
        let (shared_added, own): (Vec<_>, Vec<_>) =
            added.into_iter().partition(|(_, depth)| on_shared(*depth));
        if let Some(trees) = trees {
            // Started before the ones they replace stop, so nothing goes unheard in between.
            for (root, depth) in own {
                let started = RecommendedWatcher::new(forward(commands), Config::default())
                    .and_then(|mut native| native.watch(&root, mode(depth)).map(|()| native));
                let result = started.map(|native| {
                    trees.insert(root.clone(), native);
                });
                outcome.add(root, depth, result);
            }
        }
        let shared_gone: Vec<&PathBuf> =
            gone.iter().filter(|(_, depth)| on_shared(*depth)).map(|(root, _)| root).collect();
        let restarted = by_tree && !(shared_gone.is_empty() && shared_added.is_empty());
        // Removed first: inotify shares one watch per directory between overlapping roots.
        for root in shared_gone {
            if let Err(err) = shared.unwatch(root) {
                tracing::debug!(?root, "unwatching: {}", with_causes(&err));
            }
        }
        for (root, depth) in shared_added {
            let result = shared.watch(&root, mode(depth));
            if !outcome.add(root.clone(), depth, result)
                && depth == Depth::Tree
                && shares_directories()
                && !sheltered(&root, watched)
            {
                if let Err(err) = shared.unwatch(&root) {
                    tracing::debug!(
                        ?root,
                        "unwatching what was partly watched: {}",
                        with_causes(&err)
                    );
                }
                outcome.cleaned.push(root);
            }
        }
        // Stopped once the shared backend has the roots they leave to it.
        if let Some(trees) = trees {
            for (root, depth) in gone {
                let replaced = outcome
                    .taken
                    .iter()
                    .any(|(taken, taken_depth)| taken == root && !on_shared(*taken_depth));
                if !on_shared(*depth) && !replaced {
                    trees.remove(root);
                }
            }
        }
        (outcome, restarted)
    }

    /// Polls the directory `root`, which the native backend refused.
    fn add_polled(&mut self, root: PathBuf) {
        if self.polling.is_none() {
            let config = Config::default().with_poll_interval(POLL_INTERVAL);
            match PollWatcher::new(forward(&self.commands), config) {
                Ok(polling) => self.polling = Some(polling),
                Err(err) => tracing::error!("Could not start file polling: {}", with_causes(&err)),
            }
        }
        let via = match &mut self.polling {
            Some(polling) => match polling.watch(&root, RecursiveMode::NonRecursive) {
                Ok(()) => Via::Polling,
                Err(err) => {
                    tracing::warn!("Could not watch {root:?}: {}", with_causes(&err));
                    Via::Refused
                }
            },
            None => Via::Refused,
        };
        self.watched.insert(root, (Depth::Directory, via));
    }
}

/// What the backends heard since the last batch went out.
#[derive(Default)]
struct Batch {
    heard: HashMap<PathBuf, Seen>,
    /// Where changes went unheard; `None` is everywhere.
    lost: Vec<Option<PathBuf>>,
    first: Option<Instant>,
    last: Option<Instant>,
    /// When a backend first heard a change in it, by the clock files are stamped with.
    began: Option<SystemTime>,
}

/// What a batch heard happen at one path.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct Seen {
    created: bool,
    removed: bool,
    /// Renamed without the backend saying which way.
    renamed: bool,
    written: bool,
    /// Found inside a new directory rather than heard.
    walked: bool,
}

impl Seen {
    const CREATED: Self = Self { created: true, ..Self::NOTHING };
    const REMOVED: Self = Self { removed: true, ..Self::NOTHING };
    const NOTHING: Self =
        Self { created: false, removed: false, renamed: false, written: false, walked: false };

    fn merge(&mut self, other: Self) {
        self.created |= other.created;
        self.removed |= other.removed;
        self.renamed |= other.renamed;
        self.written |= other.written;
        self.walked |= other.walked;
    }
}

impl Batch {
    fn hear(&mut self, event: Event, now: Instant, at: SystemTime) {
        if event.need_rescan() {
            self.lose(event.paths, now);
            return;
        }
        let mut paths = event.paths;
        let seen = match event.kind {
            EventKind::Access(AccessKind::Close(AccessMode::Write))
            | EventKind::Modify(ModifyKind::Data(_)) => Seen { written: true, ..Seen::NOTHING },
            // Reads, the editor's own included.
            EventKind::Access(_) => return,
            // A rename names where it came from, then where it went.
            EventKind::Modify(ModifyKind::Name(RenameMode::Both)) => {
                if let Some(to) = paths.pop() {
                    self.note(to, Seen::CREATED);
                }
                Seen::REMOVED
            }
            EventKind::Create(_) | EventKind::Modify(ModifyKind::Name(RenameMode::To)) => {
                Seen::CREATED
            }
            EventKind::Remove(_) | EventKind::Modify(ModifyKind::Name(RenameMode::From)) => {
                Seen::REMOVED
            }
            EventKind::Modify(ModifyKind::Name(_)) => {
                Seen { removed: true, renamed: true, ..Seen::NOTHING }
            }
            _ => Seen::NOTHING,
        };
        self.began = Some(self.began.map_or(at, |began| began.min(at)));
        for path in paths {
            self.note(path, seen);
        }
        self.touch(now);
    }

    fn note(&mut self, path: PathBuf, seen: Seen) {
        self.heard.entry(path).or_default().merge(seen);
    }

    /// Records that changes under `paths`, or everywhere when there are none, went unheard.
    fn lose(&mut self, paths: Vec<PathBuf>, now: Instant) {
        if paths.is_empty() {
            self.lost.push(None);
        } else {
            self.lost.extend(paths.into_iter().map(Some));
        }
        self.touch(now);
    }

    fn touch(&mut self, now: Instant) {
        self.first.get_or_insert(now);
        self.last = Some(now);
    }

    /// When this batch goes out, if it holds anything.
    fn due(&self) -> Option<Instant> {
        Some((self.last? + SETTLE).min(self.first? + LONGEST))
    }
}

#[cfg(test)]
mod tests;
