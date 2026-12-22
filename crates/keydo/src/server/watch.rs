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

use keydo_core::buffer::BufferId;
use keydo_core::buffer::core::BufferSource;
use keydo_core::buffer::core::FileLoad;
use keydo_core::buffer::disk::Basis;
use keydo_core::buffer::disk::DiskChange;
use keydo_core::buffer::disk::DiskCheck;
use keydo_core::buffer::disk::FileStamp;
use keydo_core::buffer::disk::check_disk;
use keydo_core::buffer::events::BufferRefreshed;
use keydo_core::buffer::store::BufferStore;
use keydo_core::buffer::store::canonical;
use keydo_core::dispatch::DispatchBus;
use keydo_core::notification::Notification;
use keydo_core::notification::UserNotification;
use keydo_core::syntax::LanguageRegistry;
use keydo_core::watch::FileWatcher;
use keydo_core::watch::Watch;
use keydo_core::watch::WatchEvent;
use keydo_core::watch::WatchSpec;
use parking_lot::RwLock;
use tokio::sync::mpsc::UnboundedSender;

use crate::server::runner::ServerMsg;

/// The files the open buffers hold whole, by canonical path.
type Watched = Arc<RwLock<HashMap<PathBuf, Vec<BufferId>>>>;

/// Reloads open buffers when their files change, watching each file's directory.
pub struct BufferWatcher {
    watcher: FileWatcher,
    /// The watch on each directory an open buffer's file is in.
    dirs: HashMap<PathBuf, Watch>,
    files: Watched,
    /// The store's generation when `files` was last brought up to date.
    generation: Option<u64>,
    /// What each buffer was last warned about, so a warning is given once.
    told: HashMap<BufferId, Told>,
    /// Asks the looking thread to look at files.
    looks: Sender<Look>,
}

/// What the looking thread is asked to look at.
enum Look {
    Everything,
    At(BufferId),
    /// The buffers holding these files.
    Files(Vec<PathBuf>),
    /// The buffers holding a file in this directory.
    In(PathBuf),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Told {
    Conflict(FileStamp),
    Missing,
}

impl BufferWatcher {
    /// Fails when the thread that looks at files cannot start.
    pub fn new(
        watcher: FileWatcher,
        buffers: Arc<BufferStore>,
        runner: UnboundedSender<ServerMsg>,
    ) -> io::Result<Self> {
        let files = Watched::default();
        let checker = Checker { buffers, files: Arc::clone(&files), runner };
        let (looks, asked) = channel();
        thread::Builder::new().name("keydo-disk-look".into()).spawn(move || {
            while let Ok(look) = asked.recv() {
                // Whatever was asked while the last look ran is answered by one look.
                checker.answer(iter::once(look).chain(asked.try_iter()));
            }
        })?;
        Ok(Self {
            watcher,
            dirs: HashMap::new(),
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
            tracing::debug!("no thread to look at files");
        }
    }

    #[cfg(test)]
    pub(crate) fn watches(&self, dir: &Path) -> bool {
        self.dirs.contains_key(dir)
    }

    /// Brings the watched directories in line with the open buffers.
    pub fn follow(&mut self, buffers: &BufferStore) {
        let generation = buffers.generation();
        if self.generation == Some(generation) {
            return;
        }
        self.generation = Some(generation);
        let mut files: HashMap<PathBuf, Vec<BufferId>> = HashMap::new();
        let previous = self.files.read();
        let mut unchanged = HashSet::new();
        for buffer in buffers.values() {
            let (id, path) = {
                let buffer = buffer.read();
                match buffer.source() {
                    BufferSource::File { path, load: FileLoad::Complete } => {
                        (buffer.id(), path.clone())
                    }
                    _ => continue,
                }
            };
            let path = canonical(&path);
            if previous.get(&path).is_some_and(|ids| ids.contains(&id)) {
                unchanged.insert(id);
            }
            files.entry(path).or_default().push(id);
        }
        drop(previous);
        let wanted: HashSet<PathBuf> =
            files.keys().filter_map(|path| path.parent().map(Path::to_path_buf)).collect();
        self.told.retain(|buffer_id, _| unchanged.contains(buffer_id));
        *self.files.write() = files;

        self.dirs.retain(|dir, _| wanted.contains(dir));
        for dir in wanted {
            if !self.dirs.contains_key(&dir) {
                let watch = self.watch(dir.clone());
                self.dirs.insert(dir, watch);
            }
        }
    }

    /// Watches `dir`, handing what changes there to the looking thread.
    fn watch(&self, dir: PathBuf) -> Watch {
        let looks = self.looks.clone();
        let watched = dir.clone();
        self.watcher.watch(WatchSpec::directory(dir), move |event| {
            let look = match event {
                WatchEvent::Changed(changes) => {
                    Look::Files(changes.into_iter().map(|change| change.path).collect())
                }
                // A change made before the watch was in place, or one it missed, is found here.
                WatchEvent::Ready | WatchEvent::Rescan => Look::In(watched.clone()),
            };
            let _ = looks.send(look);
        })
    }

    /// Acts on what the watcher found on disk for one buffer.
    pub fn settle(
        &mut self,
        buffer_id: BufferId,
        check: DiskCheck,
        buffers: &BufferStore,
        loader: &LanguageRegistry,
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
                                dispatch.dispatch_event::<BufferRefreshed>(buffer_id);
                            }
                        }
                        Err(err) => tracing::error!(buffer_id, "reload not applied: {err}"),
                    }
                    None
                }
                DiskChange::Conflicted { stamp } => Some(stamp),
                DiskChange::Missing => {
                    guard.set_exists(false);
                    drop(guard);
                    // Back already, if it was renamed away and back before this settled.
                    self.ask(Look::At(buffer_id));
                    if self.tell(buffer_id, Told::Missing) {
                        dispatch.dispatch_event::<UserNotification>(Notification::warning(
                            format!("{name} was deleted on disk; its text is kept"),
                        ));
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

    /// Records `told` for `buffer_id`, returning whether it is news.
    fn tell(&mut self, buffer_id: BufferId, told: Told) -> bool {
        self.told.insert(buffer_id, told) != Some(told)
    }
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
        let mut changed = HashSet::new();
        let mut dirs = HashSet::new();
        for look in looks {
            match look {
                Look::Everything => everything = true,
                Look::At(buffer_id) => {
                    held.insert(buffer_id);
                }
                Look::Files(paths) => changed.extend(paths),
                Look::In(dir) => {
                    dirs.insert(dir);
                }
            }
        }
        {
            let files = self.files.read();
            held.extend(changed.iter().filter_map(|path| files.get(path)).flatten());
            held.extend(
                files
                    .iter()
                    .filter(|(path, _)| path.parent().is_some_and(|dir| dirs.contains(dir)))
                    .flat_map(|(_, held)| held),
            );
        }
        if everything {
            // Every buffer holding a whole file, watched yet or not.
            held.extend(self.buffers.values().iter().filter_map(|buffer| {
                let buffer = buffer.read();
                buffer.holds_whole_file().then_some(buffer.id())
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

#[cfg(test)]
mod tests {
    use std::fs;

    use keydo_core::buffer::core::Buffer;
    use tokio::sync::mpsc;

    use super::*;

    #[test]
    fn only_a_change_to_an_open_file_is_looked_at() {
        let dir = tempfile::tempdir().expect("tempdir");
        let (open, other) = (dir.path().join("open.txt"), dir.path().join("other.txt"));
        fs::write(&open, "one\n").expect("write");
        let buffers = Arc::new(BufferStore::default());
        let buffer = Buffer::builder().from_file(open.clone()).build().expect("buffer");
        let handle = buffers.insert(buffer);
        fs::write(&open, "twenty\n").expect("change it on disk");
        fs::write(&other, "other\n").expect("write other");
        let (runner, mut sent) = mpsc::unbounded_channel();
        let files = Watched::default();
        files.write().insert(canonical(&open), vec![handle.id()]);
        let checker = Checker { buffers, files, runner };

        checker.answer(
            [Look::Files(vec![canonical(&other)]), Look::Files(vec![canonical(&open)])].into_iter(),
        );

        let looked: Vec<BufferId> = iter::from_fn(|| sent.try_recv().ok())
            .map(|msg| match msg {
                ServerMsg::Disk { buffer_id, .. } => buffer_id,
                _ => panic!("only disk changes are sent"),
            })
            .collect();
        assert_eq!(looked, [handle.id()]);
    }
}
