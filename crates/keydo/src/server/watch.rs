//! Reloads open buffers when their files change on disk.

use std::collections::HashMap;
use std::collections::HashSet;
use std::io;
use std::iter;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::Sender;
use std::sync::mpsc::channel;
use std::thread;
use std::time::Duration;

use keydo_core::buffer::BufferId;
use keydo_core::buffer::core::BufferSource;
use keydo_core::buffer::core::FileLoad;
use keydo_core::buffer::disk::Basis;
use keydo_core::buffer::disk::DiskChange;
use keydo_core::buffer::disk::DiskCheck;
use keydo_core::buffer::disk::FileStamp;
use keydo_core::buffer::disk::check_disk;
use keydo_core::buffer::events::RefreshedBuffer;
use keydo_core::buffer::store::BufferStore;
use keydo_core::buffer::store::canonical;
use keydo_core::dispatch::DispatchBus;
use keydo_core::notification::Notification;
use keydo_core::notification::UserNotification;
use keydo_core::syntax::Loader;
use notify::PollWatcher;
use notify::RecommendedWatcher;
use notify::RecursiveMode;
use notify::Watcher;
use notify_debouncer_mini::Config;
use notify_debouncer_mini::DebounceEventHandler;
use notify_debouncer_mini::DebounceEventResult;
use notify_debouncer_mini::DebouncedEventKind;
use notify_debouncer_mini::Debouncer;
use notify_debouncer_mini::new_debouncer_opt;
use parking_lot::RwLock;
use tokio::sync::mpsc::UnboundedSender;

use crate::server::runner::ServerMsg;

/// How long a file must go unchanged before it is looked at, so one save is one reload.
const SETTLE: Duration = Duration::from_millis(100);

/// How often the polling fallback looks at the watched directories.
const POLL_INTERVAL: Duration = Duration::from_secs(2);

/// The files the open buffers hold whole, by canonical path.
type Watched = Arc<RwLock<HashMap<PathBuf, Vec<BufferId>>>>;

/// Reloads open buffers when their files change, watching each file's directory.
pub struct FileWatcher {
    native: Option<Debouncer<RecommendedWatcher>>,
    /// Started for the directories the native watcher cannot take.
    polling: Option<Debouncer<PollWatcher>>,
    checker: Checker,
    /// Directories being watched, and by which watcher.
    dirs: HashMap<PathBuf, Via>,
    /// Directories wanted that do not exist yet, tried on every pass until they do.
    pending: HashSet<PathBuf>,
    files: Watched,
    /// The store's generation when `files` was last brought up to date.
    generation: Option<u64>,
    /// What each buffer was last warned about, so a warning is given once.
    told: HashMap<BufferId, Told>,
    /// Asks the sweeper thread to look at files again.
    looks: Sender<Look>,
}

/// What the sweeper thread is asked to look at.
enum Look {
    Everything,
    At(BufferId),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Via {
    Native,
    Polling,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Told {
    Conflict(FileStamp),
    Missing,
}

impl FileWatcher {
    /// Fails when the thread that looks at files again cannot start.
    pub fn new(buffers: Arc<BufferStore>, runner: UnboundedSender<ServerMsg>) -> io::Result<Self> {
        let files = Watched::default();
        let checker = Checker { buffers, files: Arc::clone(&files), runner };
        let native = new_debouncer_opt(debouncing(), checker.clone())
            .inspect_err(|err| tracing::warn!("native file watching unavailable, polling: {err}"))
            .ok();
        let (looks, asked) = channel();
        let sweeper = checker.clone();
        thread::Builder::new().name("keydo-disk-sweep".into()).spawn(move || {
            while let Ok(look) = asked.recv() {
                // Whatever was asked while the last look ran is answered by one look.
                sweeper.answer(iter::once(look).chain(asked.try_iter()));
            }
        })?;
        Ok(Self {
            native,
            polling: None,
            checker,
            dirs: HashMap::new(),
            pending: HashSet::new(),
            files,
            generation: None,
            told: HashMap::new(),
            looks,
        })
    }

    /// Looks at every open file again off the main loop, for changes a watcher missed.
    pub fn sweep(&self) {
        self.ask(Look::Everything);
    }

    fn ask(&self, look: Look) {
        if self.looks.send(look).is_err() {
            tracing::debug!("no sweeper to look at files again");
        }
    }

    #[cfg(test)]
    pub(crate) fn watches(&self, dir: &Path) -> bool {
        self.dirs.contains_key(dir)
    }

    /// Hands the watcher a change to `path` on a thread of its own, as the OS would.
    #[cfg(test)]
    pub(crate) fn notice(&self, path: &Path, kind: DebouncedEventKind) {
        let event = notify_debouncer_mini::DebouncedEvent::new(path.to_path_buf(), kind);
        let mut checker = self.checker.clone();
        thread::scope(|scope| {
            scope.spawn(move || checker.handle_event(Ok(vec![event])));
        });
    }

    /// Brings the watched directories in line with the open buffers.
    pub fn follow(&mut self, buffers: &BufferStore) {
        let generation = buffers.generation();
        let mut unwanted = Vec::new();
        if self.generation != Some(generation) {
            self.generation = Some(generation);
            unwanted = self.refresh_wanted(buffers);
        }
        let ready: Vec<PathBuf> = self.pending.iter().filter(|dir| dir.is_dir()).cloned().collect();
        for dir in &ready {
            self.pending.remove(dir);
        }
        self.rewatch(unwanted, ready);
    }

    /// Recomputes the watched files, returning the directories no longer wanted.
    fn refresh_wanted(&mut self, buffers: &BufferStore) -> Vec<(PathBuf, Via)> {
        let mut files: HashMap<PathBuf, Vec<BufferId>> = HashMap::new();
        for buffer in buffers.values() {
            let (id, path) = {
                let buffer = buffer.read();
                match &buffer.source {
                    BufferSource::File { path, load: FileLoad::Complete } => {
                        (buffer.id, path.clone())
                    }
                    _ => continue,
                }
            };
            files.entry(canonical(&path)).or_default().push(id);
        }
        let wanted: HashSet<PathBuf> =
            files.keys().filter_map(|path| path.parent().map(Path::to_path_buf)).collect();
        let open: HashSet<BufferId> = files.values().flatten().copied().collect();
        self.told.retain(|buffer_id, _| open.contains(buffer_id));
        *self.files.write() = files;

        let unwanted: Vec<PathBuf> =
            self.dirs.keys().filter(|dir| !wanted.contains(*dir)).cloned().collect();
        self.pending = wanted.into_iter().filter(|dir| !self.dirs.contains_key(dir)).collect();
        unwanted.into_iter().filter_map(|dir| self.dirs.remove_entry(&dir)).collect()
    }

    /// Stops watching `gone` and starts on `added`, polling what the native watcher cannot take.
    fn rewatch(&mut self, gone: Vec<(PathBuf, Via)>, added: Vec<PathBuf>) {
        let (native_gone, polled_gone): (Vec<_>, Vec<_>) =
            gone.into_iter().partition(|(_, via)| *via == Via::Native);
        let polled = match &mut self.native {
            Some(native) => {
                let Batched { taken, mut refused, failed } =
                    batch(native.watcher(), &native_gone, added);
                self.dirs.extend(taken.into_iter().map(|dir| (dir, Via::Native)));
                if let Some(err) = failed {
                    // Every native watch may be gone with it, so polling takes them all.
                    tracing::warn!("native file watching stopped, polling: {err}");
                    self.native = None;
                    let native: Vec<PathBuf> = self
                        .dirs
                        .iter()
                        .filter(|(_, via)| **via == Via::Native)
                        .map(|(dir, _)| dir.clone())
                        .collect();
                    for dir in &native {
                        self.dirs.remove(dir);
                    }
                    refused.extend(native);
                }
                refused
            }
            None => added,
        };
        if polled.is_empty() && polled_gone.is_empty() {
            return;
        }
        let Some(polling) = self.polling() else { return };
        let Batched { taken, refused, failed } = batch(polling.watcher(), &polled_gone, polled);
        self.dirs.extend(taken.into_iter().map(|dir| (dir, Via::Polling)));
        if let Some(err) = failed {
            tracing::error!("file polling stopped: {err}");
        }
        for dir in refused {
            if dir.is_dir() {
                tracing::warn!(?dir, "not watched until the open buffers change");
            } else {
                self.pending.insert(dir);
            }
        }
    }

    fn polling(&mut self) -> Option<&mut Debouncer<PollWatcher>> {
        if self.polling.is_none() {
            let config = notify::Config::default().with_poll_interval(POLL_INTERVAL);
            match new_debouncer_opt(debouncing().with_notify_config(config), self.checker.clone()) {
                Ok(polling) => self.polling = Some(polling),
                Err(err) => tracing::error!("file polling unavailable: {err}"),
            }
        }
        self.polling.as_mut()
    }

    fn unwatch(&mut self, dir: &Path) {
        let result = match self.dirs.remove(dir) {
            Some(Via::Native) => self.native.as_mut().map(|native| native.watcher().unwatch(dir)),
            Some(Via::Polling) => {
                self.polling.as_mut().map(|polling| polling.watcher().unwatch(dir))
            }
            None => None,
        };
        if let Some(Err(err)) = result {
            tracing::debug!(?dir, "unwatching: {err}");
        }
    }

    /// Acts on what the watcher found on disk for one buffer.
    pub fn settle(
        &mut self,
        buffer_id: BufferId,
        check: DiskCheck,
        buffers: &BufferStore,
        loader: &Loader,
        dispatch: &DispatchBus,
    ) {
        let Some(buffer) = buffers.get(buffer_id) else { return };
        let name = shown(&check.basis.path);
        let conflicted = {
            // Decided and acted on under one lock, so a save cannot land in between.
            let mut guard = buffer.write();
            let stale = Basis::of(&guard).as_ref() != Some(&check.basis)
                || matches!(check.change, DiskChange::Conflicted { .. }) && !guard.is_modified();
            if stale {
                drop(guard);
                // The buffer moved on since its file was looked at, so it is looked at again.
                self.ask(Look::At(buffer_id));
                return;
            }
            match check.change {
                // Typed into since the file was read.
                DiskChange::Changed(reload) if guard.is_modified() => reload.on_disk.stamp,
                DiskChange::Changed(reload) => {
                    let reloaded = guard.reload(reload, loader);
                    drop(guard);
                    match reloaded {
                        Ok(changed) => {
                            self.told.remove(&buffer_id);
                            if changed {
                                dispatch.dispatch_event::<RefreshedBuffer>(buffer_id);
                            }
                        }
                        Err(err) => tracing::error!(buffer_id, "reload not applied: {err}"),
                    }
                    None
                }
                DiskChange::Conflicted { stamp } => Some(stamp),
                DiskChange::Missing => {
                    guard.exists = false;
                    drop(guard);
                    // Back already, if it was renamed away and back before this settled.
                    self.ask(Look::At(buffer_id));
                    if self.tell(buffer_id, Told::Missing) {
                        dispatch.dispatch_event::<UserNotification>(Notification::warning(
                            format!("{name} was deleted on disk; its text is kept"),
                        ));
                    }
                    // A deleted directory's watch dies with it, so it is re-added once back.
                    if let Some(dir) = self.watched_dir(buffer_id)
                        && self.dirs.contains_key(&dir)
                        && !dir.is_dir()
                    {
                        self.unwatch(&dir);
                        self.pending.insert(dir);
                    }
                    None
                }
            }
        };
        if let Some(stamp) = conflicted
            && self.tell(buffer_id, Told::Conflict(stamp))
        {
            dispatch.dispatch_event::<UserNotification>(Notification::warning(format!(
                "{name} changed on disk; your unsaved changes are kept"
            )));
        }
    }

    /// The directory `buffer_id`'s file was watched in, as it resolved while it existed.
    fn watched_dir(&self, buffer_id: BufferId) -> Option<PathBuf> {
        let files = self.files.read();
        let (path, _) = files.iter().find(|(_, held)| held.contains(&buffer_id))?;
        path.parent().map(Path::to_path_buf)
    }

    /// Records `told` for `buffer_id`, returning whether it is news.
    fn tell(&mut self, buffer_id: BufferId, told: Told) -> bool {
        self.told.insert(buffer_id, told) != Some(told)
    }
}

fn debouncing() -> Config {
    Config::default().with_timeout(SETTLE)
}

/// What a batch of watch changes did with the directories it added.
struct Batched {
    taken: Vec<PathBuf>,
    refused: Vec<PathBuf>,
    /// Why the batch could not be applied, refusing every directory it added.
    failed: Option<notify::Error>,
}

/// Removes `gone` and adds `added` in one change.
fn batch(watcher: &mut dyn Watcher, gone: &[(PathBuf, Via)], added: Vec<PathBuf>) -> Batched {
    let mut batched = Batched { taken: Vec::new(), refused: Vec::new(), failed: None };
    if gone.is_empty() && added.is_empty() {
        return batched;
    }
    let mut paths = watcher.paths_mut();
    for (dir, _) in gone {
        if let Err(err) = paths.remove(dir) {
            tracing::debug!(?dir, "unwatching: {err}");
        }
    }
    for dir in added {
        match paths.add(&dir, RecursiveMode::NonRecursive) {
            Ok(()) => batched.taken.push(dir),
            Err(err) => {
                tracing::debug!(?dir, "not watched: {err}");
                batched.refused.push(dir);
            }
        }
    }
    if let Err(err) = paths.commit() {
        batched.refused.append(&mut batched.taken);
        batched.failed = Some(err);
    }
    batched
}

/// `path` relative to where the server runs, when it is inside it.
fn shown(path: &Path) -> String {
    std::env::current_dir()
        .ok()
        .and_then(|dir| path.strip_prefix(dir).ok().map(Path::to_path_buf))
        .unwrap_or_else(|| path.to_path_buf())
        .display()
        .to_string()
}

/// Reads and diffs the files that changed, off the main loop, and sends what it found there.
#[derive(Clone)]
struct Checker {
    buffers: Arc<BufferStore>,
    files: Watched,
    runner: UnboundedSender<ServerMsg>,
}

impl Checker {
    /// Looks at the files `looks` ask for, each once.
    fn answer(&self, looks: impl Iterator<Item = Look>) {
        let mut held = HashSet::new();
        let mut everything = false;
        for look in looks {
            match look {
                Look::Everything => everything = true,
                Look::At(buffer_id) => {
                    held.insert(buffer_id);
                }
            }
        }
        if everything {
            // Every buffer holding a whole file, watched yet or not.
            held.extend(self.buffers.values().iter().filter_map(|buffer| {
                let buffer = buffer.read();
                buffer.holds_whole_file().then_some(buffer.id)
            }));
        }
        self.check(held);
    }

    /// Looks at each buffer's file and sends what changed there.
    fn check(&self, held: impl IntoIterator<Item = BufferId>) {
        for buffer_id in held {
            let Some(buffer) = self.buffers.get(buffer_id) else { continue };
            match check_disk(&buffer) {
                Ok(Some(check)) => {
                    if self.runner.send(ServerMsg::Disk { buffer_id, check }).is_err() {
                        return;
                    }
                }
                Ok(None) => {}
                Err(err) => tracing::warn!(buffer_id, "looking at a file on disk: {err}"),
            }
        }
    }
}

impl DebounceEventHandler for Checker {
    fn handle_event(&mut self, event: DebounceEventResult) {
        let events = match event {
            Ok(events) => events,
            Err(err) => {
                tracing::warn!("file watching: {err}");
                return;
            }
        };
        // A file still being written is looked at once it settles.
        let changed: HashSet<PathBuf> = events
            .into_iter()
            .filter(|event| event.kind == DebouncedEventKind::Any)
            .map(|event| canonical(&event.path))
            .collect();
        let held: Vec<BufferId> = {
            let files = self.files.read();
            changed.iter().filter_map(|path| files.get(path)).flatten().copied().collect()
        };
        self.check(held);
    }
}
