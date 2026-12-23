use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering;

use ahash::AHashMap;
use parking_lot::Mutex;
use parking_lot::RwLock;
use snafu::OptionExt;
use snafu::Snafu;

use super::BufferId;
use super::BufferMap;
use super::core::Buffer;
use super::core::BufferLifetime;
use super::core::BufferSource;
use super::core::FileLoad;
use super::disk::destination;
use super::events::Retarget;
use super::events::SavedFile;
use crate::buffer::shared::SharedBuffer;
use crate::editorconfig::EditorConfigProperties;
use crate::formatting::jobs::Requests;

/// What a call reads of the open buffers. Clone is an `Arc` clone, for workers and closures;
/// the store's writes are on [`CtxMut`](crate::context::CtxMut).
#[derive(Clone)]
pub struct BufferReads(pub(crate) Arc<BufferStore>);

impl BufferReads {
    pub fn get(&self, id: BufferId) -> Option<SharedBuffer> {
        self.0.get(id)
    }

    pub fn get_from_handle(&self, buffer_handle: &BufferHandle) -> SharedBuffer {
        self.0.get_from_handle(buffer_handle)
    }

    pub fn lease(&self, id: BufferId) -> Option<BufferHandle> {
        self.0.lease(id)
    }

    pub fn values(&self) -> Vec<SharedBuffer> {
        self.0.values()
    }

    pub fn under(&self, path: &Path) -> Vec<(BufferId, PathBuf)> {
        self.0.under(path)
    }

    pub fn holding_file(&self, path: &Path) -> Vec<BufferId> {
        self.0.holding_file(path)
    }

    pub fn contains(&self, id: BufferId) -> bool {
        self.0.contains(id)
    }

    pub fn generation(&self) -> u64 {
        self.0.generation()
    }
}

/// The open buffers. A buffer stays until [`BufferStore::remove`] removes it, or, built
/// [`while_held`](super::core::BufferBuilder::while_held), until its last [`BufferHandle`] drops.
pub struct BufferStore {
    buffers: RwLock<BufferMap>,
    leases: RwLock<LeaseRegistry>,
    closed: RwLock<Vec<BufferId>>,
    retargeted: RwLock<Vec<Retarget>>,
    /// Saves made on the loop, announced after the edits and moves made before them.
    saved: RwLock<Vec<SavedFile>>,
    /// Advanced whenever a buffer opens, closes or moves to another path.
    generation: AtomicU64,
    /// Handles to drop once no buffer is locked; see [`BufferHandle::release_later`].
    released: Mutex<Vec<BufferHandle>>,
    /// The format requests waiting for a formatter or out with one.
    pub(crate) formatting: Arc<Requests>,
}

impl BufferStore {
    pub fn new() -> Self {
        Self {
            buffers: RwLock::new(BufferMap::default()),
            leases: RwLock::new(LeaseRegistry::new()),
            closed: RwLock::new(Vec::new()),
            retargeted: RwLock::new(Vec::new()),
            saved: RwLock::new(Vec::new()),
            generation: AtomicU64::new(0),
            released: Mutex::default(),
            formatting: Arc::default(),
        }
    }

    pub fn insert(self: &Arc<Self>, buffer: Buffer) -> BufferHandle {
        let id = buffer.id;
        let lifetime = buffer.lifetime();
        let mut leases = self.leases.write();
        self.buffers.write().insert(id, SharedBuffer::new(buffer));
        leases.register(id, lifetime);
        self.advance();
        BufferHandle { id, owner: Arc::clone(self) }
    }

    pub fn get(&self, id: BufferId) -> Option<SharedBuffer> {
        self.buffers.read().get(&id).cloned()
    }

    pub fn get_from_handle(&self, buffer_handle: &BufferHandle) -> SharedBuffer {
        self.buffers.read().get(&buffer_handle.id()).expect("It is impossible (theoretically) to have a BufferHandle that does not resolve to a buffer").clone()
    }

    pub fn lease(self: &Arc<Self>, id: BufferId) -> Option<BufferHandle> {
        self.leases.write().acquire(id).then(|| BufferHandle { id, owner: Arc::clone(self) })
    }

    pub fn values(&self) -> Vec<SharedBuffer> {
        self.buffers.read().values().cloned().collect()
    }

    /// Points each file buffer at its new path and returns the ones that moved.
    #[doc(hidden)]
    pub fn retarget(&self, moves: &[(BufferId, PathBuf)]) -> Vec<(Retarget, SharedBuffer)> {
        let buffers = self.buffers.read();
        let moved: Vec<_> = moves
            .iter()
            .filter_map(|(id, to)| {
                let buffer = buffers.get(id)?;
                let editorconfig = EditorConfigProperties::find(to);
                let mut guard = buffer.write();
                let BufferSource::File { path, load } = &guard.source else { return None };
                let from = path.clone();
                let load = load.clone();
                guard.set_file_source(to.clone(), load, &editorconfig);
                drop(guard);
                Some((Retarget::new(*id, from, to.clone()), buffer.clone()))
            })
            .collect();
        for (retarget, _) in &moved {
            self.record_retarget(retarget.clone());
        }
        moved
    }

    pub(crate) fn record_retarget(&self, retarget: Retarget) {
        let mut retargeted = self.retargeted.write();
        match retargeted.iter_mut().find(|queued| queued.buffer_id == retarget.buffer_id) {
            Some(queued) => queued.to = retarget.to,
            None => retargeted.push(retarget),
        }
        self.advance();
    }

    /// Every buffer whose file is `path` or inside it, with its path inside; asked while it exists.
    pub fn under(&self, path: &Path) -> Vec<(BufferId, PathBuf)> {
        let wanted = canonical(path);
        self.buffers
            .read()
            .values()
            .filter_map(|buffer| {
                let buffer = buffer.read();
                let BufferSource::File { path: held, .. } = &buffer.source else { return None };
                let inside = canonical(held).strip_prefix(&wanted).ok()?.to_path_buf();
                Some((buffer.id, inside))
            })
            .collect()
    }

    /// Every buffer holding all of the file at `path`, matched with symlinks resolved. Opening a
    /// file reuses its buffer, so there is at most one. A partial load, such as a picker's
    /// preview, holds only a slice of the file, so it does not count.
    pub fn holding_file(&self, path: &Path) -> Vec<BufferId> {
        let wanted = canonical(path);
        self.buffers
            .read()
            .values()
            .filter_map(|buffer| {
                let buffer = buffer.read();
                let BufferSource::File { path: held, load: FileLoad::Complete } = &buffer.source
                else {
                    return None;
                };
                (canonical(held) == wanted).then_some(buffer.id)
            })
            .collect()
    }

    pub fn contains(&self, id: BufferId) -> bool {
        self.buffers.read().contains_key(&id)
    }

    /// Removes the buffer, failing while any handle to it is held: a window showing it holds one.
    pub fn remove(&self, id: BufferId) -> Result<(), RemoveBufferError> {
        let _removed = {
            // Held across the removal, so no handle can be taken in between.
            let mut leases = self.leases.write();
            leases.unregister(id)?;
            self.closed.write().push(id);
            let removed = self.buffers.write().remove(&id);
            self.advance();
            removed
        };
        Ok(())
    }

    /// Takes the buffers closed since the last call.
    #[doc(hidden)]
    pub fn take_closed(&self) -> Vec<BufferId> {
        let released = std::mem::take(&mut *self.released.lock());
        drop(released);
        std::mem::take(&mut *self.closed.write())
    }

    /// A count that changes whenever a buffer opens, closes or moves to another path.
    pub fn generation(&self) -> u64 {
        self.generation.load(Ordering::Acquire)
    }

    fn advance(&self) {
        self.generation.fetch_add(1, Ordering::AcqRel);
    }

    pub(crate) fn record_saved(&self, saved: SavedFile) {
        self.saved.write().push(saved);
    }

    /// Takes the saves made on the loop since the last call, oldest first. Announce them after
    /// the edits and [moves](Self::take_retargeted), which a save's listeners expect to have heard.
    #[doc(hidden)]
    pub fn take_saved(&self) -> Vec<SavedFile> {
        std::mem::take(&mut *self.saved.write())
    }

    /// Takes the open buffers pointed at a new path since the last call, one move each.
    #[doc(hidden)]
    pub fn take_retargeted(&self) -> Vec<Retarget> {
        let mut retargeted = std::mem::take(&mut *self.retargeted.write());
        let buffers = self.buffers.read();
        retargeted.retain(|moved| {
            moved.from.as_ref() != Some(&moved.to) && buffers.contains_key(&moved.buffer_id)
        });
        retargeted
    }
}

/// `path` with its symlinks resolved. A file not on disk yet resolves through its directory, or
/// stands as it is when that is missing too.
pub fn canonical(path: &Path) -> PathBuf {
    destination(path).unwrap_or_else(|_| path.to_path_buf())
}

impl Default for BufferStore {
    fn default() -> Self {
        Self::new()
    }
}

/// Why [`BufferStore::remove`] failed.
#[derive(Debug, Snafu, PartialEq, Eq)]
#[non_exhaustive]
pub enum RemoveBufferError {
    #[snafu(display("buffer {buffer_id} is not open"))]
    #[non_exhaustive]
    NotOpen { buffer_id: BufferId },
    #[snafu(display("buffer {buffer_id} is still held by {handles} handles"))]
    #[non_exhaustive]
    InUse { buffer_id: BufferId, handles: usize },
}

/// Every open buffer's lifetime and how many handles are held on it.
struct LeaseRegistry {
    buffers: AHashMap<BufferId, Leases>,
}

struct Leases {
    lifetime: BufferLifetime,
    handles: usize,
}

impl LeaseRegistry {
    fn new() -> Self {
        Self { buffers: AHashMap::new() }
    }

    /// Records a new buffer and the first handle on it.
    fn register(&mut self, buffer_id: BufferId, lifetime: BufferLifetime) {
        self.buffers.insert(buffer_id, Leases { lifetime, handles: 1 });
    }

    /// Counts a new handle on `buffer_id`. Returns `false` when it is not open.
    fn acquire(&mut self, buffer_id: BufferId) -> bool {
        let Some(leases) = self.buffers.get_mut(&buffer_id) else {
            return false;
        };
        leases.handles += 1;
        true
    }

    /// Releases a handle. Returns whether the buffer goes with it.
    fn release(&mut self, buffer_id: BufferId) -> bool {
        let Some(leases) = self.buffers.get_mut(&buffer_id) else {
            return false;
        };
        leases.handles -= 1;
        let unheld = leases.handles == 0 && leases.lifetime == BufferLifetime::WhileHeld;
        if unheld {
            self.buffers.remove(&buffer_id);
        }
        unheld
    }

    fn unregister(&mut self, buffer_id: BufferId) -> Result<(), RemoveBufferError> {
        let handles = self.buffers.get(&buffer_id).context(NotOpenSnafu { buffer_id })?.handles;
        if handles > 0 {
            return InUseSnafu { buffer_id, handles }.fail();
        }
        self.buffers.remove(&buffer_id);
        Ok(())
    }
}

pub struct BufferHandle {
    id: BufferId,
    owner: Arc<BufferStore>,
}

impl Clone for BufferHandle {
    fn clone(&self) -> Self {
        let open = self.owner.leases.write().acquire(self.id);
        assert!(open, "a held buffer cannot be removed");
        Self { id: self.id, owner: Arc::clone(&self.owner) }
    }
}

impl BufferHandle {
    pub fn id(&self) -> BufferId {
        self.id
    }

    /// Drops this handle at the next [`BufferStore::take_closed`], for code holding a buffer's
    /// lock, under which the store's locks must not be taken.
    pub(crate) fn release_later(self) {
        let owner = Arc::clone(&self.owner);
        owner.released.lock().push(self);
    }
}

impl Drop for BufferHandle {
    fn drop(&mut self) {
        // Freed once the locks are released, so dropping a large buffer does not stall the store.
        let _removed = {
            let mut leases = self.owner.leases.write();
            if !leases.release(self.id) {
                return;
            }
            self.owner.closed.write().push(self.id);
            let removed = self.owner.buffers.write().remove(&self.id);
            self.owner.advance();
            removed
        };
    }
}

#[cfg(test)]
mod tests {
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
        let dir =
            std::env::temp_dir().join(format!("keydo-store-{name}-{}", rand::random::<u64>()));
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

        store
            .retarget(&[(back.id(), PathBuf::from("/work/bar.rs")), (closed, "/work/x.rs".into())]);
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
        under.sort_unstable();
        let mut expected =
            vec![(inside.id(), PathBuf::from("foo.rs")), (deeper.id(), "nested/bar.rs".into())];
        expected.sort_unstable();

        assert_eq!(under, expected);
        assert_eq!(store.under(Path::new("/work/src/foo.rs")), [(inside.id(), PathBuf::new())]);
    }

    #[test]
    fn a_moved_buffer_indents_by_the_editorconfig_where_it_went() {
        let dir = scratch("editorconfig");
        for (sub, style, ending) in [("tabs", "tab", "lf"), ("spaces", "space", "crlf")] {
            std::fs::create_dir_all(dir.join(sub)).expect("dir");
            let config =
                format!("root = true\n[*]\nindent_style = {style}\nend_of_line = {ending}\n");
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
    fn a_handle_released_later_lets_go_at_the_next_take_of_closed_buffers() {
        let store = store();
        let held = Buffer::builder().while_held().from_rope("held", Rope::new()).build();
        let handle = store.insert(held.expect("buffer"));
        let id = handle.id();

        handle.release_later();
        assert!(store.contains(id), "still held until the store takes it");

        assert_eq!(store.take_closed(), [id]);
        assert!(!store.contains(id));
        assert!(store.lease(id).is_none(), "no lease is left to take");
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
}
