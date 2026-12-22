use std::fs;
use std::fs::File;
use std::fs::Metadata;
use std::io;
use std::io::Seek;
use std::os::unix::fs::MetadataExt;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::path::PathBuf;

use encoding_rs as encoding;
use ropey::Rope;
use snafu::OptionExt;
use snafu::ResultExt;
use snafu::Snafu;
use tempfile::NamedTempFile;

use crate::buffer::BufferId;
use crate::buffer::core::Buffer;
use crate::buffer::disk::Basis;
use crate::buffer::disk::FileStamp;
use crate::buffer::disk::destination;
use crate::buffer::events::BufferSaved;
use crate::buffer::shared::SharedBuffer;
use crate::dispatch::DispatchBus;
use crate::history::RevisionId;
use crate::notification::Notification;
use crate::notification::UserNotification;

mod encode;
mod target;

pub use target::SaveTarget;

#[derive(Debug, Snafu)]
#[non_exhaustive]
pub enum SaveBufferError {
    #[snafu(display("The buffer no longer holds the original document"))]
    #[non_exhaustive]
    SourceChanged,

    #[snafu(display("The buffer has no file path"))]
    #[non_exhaustive]
    NoPath,

    #[snafu(display("Cannot save a buffer holding only part of the file"))]
    #[non_exhaustive]
    PartialFile,

    #[snafu(display("Already open in Keydo: {path:?}"))]
    #[non_exhaustive]
    AlreadyOpen { path: PathBuf },

    #[snafu(display("Save As would overwrite multiple hard links: {path:?}"))]
    #[non_exhaustive]
    MultipleLinks { path: PathBuf },

    #[snafu(display("File modified by an external process: {path:?}"))]
    #[non_exhaustive]
    ModifiedExternally { path: PathBuf },

    #[snafu(display("Path is read only: {path:?}"))]
    #[non_exhaustive]
    ReadOnly { path: PathBuf },

    #[snafu(display("Not a regular file: {path:?}"))]
    #[non_exhaustive]
    IrregularFile { path: PathBuf },

    #[snafu(display("Could not save {path:?}: {source}"))]
    #[non_exhaustive]
    WriteFile { path: PathBuf, source: io::Error },

    #[snafu(display("Could not restore {path:?}: {source}. Original contents kept at {backup:?}"))]
    #[non_exhaustive]
    RestoreBackup { path: PathBuf, backup: PathBuf, source: io::Error },
}

struct Snapshot {
    text: Rope,
    revision: RevisionId,
    encoding: &'static encoding::Encoding,
    has_bom: bool,
    ticket: u64,
}

impl Snapshot {
    fn take(buffer: &mut Buffer) -> Self {
        Self {
            text: buffer.rope.clone(),
            revision: buffer.history.seal_current(),
            encoding: buffer.encoding,
            has_bom: buffer.has_bom,
            ticket: buffer.take_save_ticket(),
        }
    }

    fn mark_saved(self, buffer: &mut Buffer, newest: &mut u64, stamp: Option<FileStamp>) {
        *newest = self.ticket;
        buffer.exists = true;
        buffer.saved_stamp = stamp;
        buffer.history.mark_saved(self.revision);
    }
}

struct FileSave {
    path: PathBuf,
    snapshot: Snapshot,
}

impl FileSave {
    fn take(buffer: &SharedBuffer) -> Result<Self, SaveBufferError> {
        let mut guard = buffer.write();
        let path = guard.source.path().context(NoPathSnafu)?.to_owned();
        if !guard.holds_whole_file() {
            return PartialFileSnafu.fail();
        }
        Ok(Self { path, snapshot: Snapshot::take(&mut guard) })
    }

    fn write(self, buffer: &SharedBuffer, newest: &mut u64) -> Result<BufferId, SaveBufferError> {
        // Read the disk stamp only after the preceding save completes.
        let basis = Basis::of(&buffer.read())
            .filter(|basis| basis.path == self.path)
            .context(SourceChangedSnafu)?;
        let snapshot = self.snapshot;
        let stamp = write_snapshot(&basis, &snapshot.text, snapshot.encoding, snapshot.has_bom)?;
        let mut guard = buffer.write();
        if guard.source.path() != Some(self.path.as_path()) {
            return SourceChangedSnafu.fail();
        }
        snapshot.mark_saved(&mut guard, newest, stamp);
        Ok(guard.id)
    }
}

/// Save a whole file on the calling thread. Waits for any write or disk check already in
/// progress, then writes the current revision and dispatches [`BufferSaved`] before returning.
/// Errors go to the caller. Use [`SaveTarget`] to give a scratch buffer a path.
pub fn save_buffer_sync(
    buffer: &SharedBuffer,
    dispatch: &DispatchBus,
) -> Result<(), SaveBufferError> {
    let saving = buffer.read().saving();
    let id = {
        let mut newest = saving.lock();
        FileSave::take(buffer)?.write(buffer, &mut newest)?
    };
    dispatch.dispatch_event::<BufferSaved>(id);
    Ok(())
}

/// Queue a file snapshot for writing. A newer write can supersede a queued snapshot.
/// The writer sends [`BufferSaved`] on success and [`UserNotification`] on failure.
pub fn save_buffer(buffer: SharedBuffer, dispatch: DispatchBus) {
    let save = match FileSave::take(&buffer) {
        Ok(save) => save,
        Err(SaveBufferError::NoPath) => {
            tracing::warn!("Skipping save for non-file buffer {}", buffer.read().id);
            return;
        }
        Err(err) => return failed(&dispatch, err),
    };
    tokio::task::spawn_blocking(move || {
        let saving = buffer.read().saving();
        let result = {
            let mut newest = saving.lock();
            if *newest > save.snapshot.ticket {
                return;
            }
            save.write(&buffer, &mut newest)
        };
        match result {
            Ok(id) => dispatch.dispatch_event::<BufferSaved>(id),
            Err(err) => failed(&dispatch, err),
        }
    });
}

fn failed(dispatch: &DispatchBus, err: SaveBufferError) {
    tracing::error!("Save failed: {err:#}");
    dispatch.dispatch_event::<UserNotification>(Notification::error(format!("Save failed: {err}")));
}

fn inspect(path: &Path) -> Result<Option<Metadata>, SaveBufferError> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(err).context(WriteFileSnafu { path }),
    };
    if !metadata.is_file() {
        return IrregularFileSnafu { path }.fail();
    }
    if metadata.permissions().readonly() {
        return ReadOnlySnafu { path }.fail();
    }
    Ok(Some(metadata))
}

fn write_snapshot(
    basis: &Basis,
    text: &Rope,
    encoding: &'static encoding::Encoding,
    has_bom: bool,
) -> Result<Option<FileStamp>, SaveBufferError> {
    let target = destination(&basis.path).context(WriteFileSnafu { path: &basis.path })?;
    let path = target.as_path();
    let original = inspect(path)?;
    let changed = match &original {
        Some(meta) => {
            !basis.existed || basis.saved.is_some_and(|saved| FileStamp::of(meta) != Some(saved))
        }
        None => basis.existed && basis.saved.is_some(),
    };
    if changed {
        return ModifiedExternallySnafu { path }.fail();
    }
    let staged = stage(path, original.as_ref(), text, encoding, has_bom)?;
    publish(path, original, staged)
}

fn stage(
    path: &Path,
    original: Option<&Metadata>,
    text: &Rope,
    encoding: &'static encoding::Encoding,
    has_bom: bool,
) -> Result<NamedTempFile, SaveBufferError> {
    let parent = path.parent().unwrap_or(Path::new("."));
    let mut builder = tempfile::Builder::new();
    builder.prefix(".keydo-");
    if original.is_none() {
        // Apply the process umask as File::create would for a new document.
        builder.permissions(fs::Permissions::from_mode(0o666));
    }
    let mut staged = builder.tempfile_in(parent).context(WriteFileSnafu { path })?;
    encode::write_text(&mut staged, encoding, has_bom, text).context(WriteFileSnafu { path })?;
    if let Some(meta) = original {
        staged.as_file().set_permissions(meta.permissions()).context(WriteFileSnafu { path })?;
    }
    staged.as_file().sync_all().context(WriteFileSnafu { path })?;

    Ok(staged)
}

fn publish(
    path: &Path,
    original: Option<Metadata>,
    staged: NamedTempFile,
) -> Result<Option<FileStamp>, SaveBufferError> {
    let written = if let Some(meta) = original {
        let current = inspect(path)?;
        if !current.is_some_and(|now| same_file(&meta, &now)) {
            return ModifiedExternallySnafu { path }.fail();
        }
        if meta.nlink() > 1 {
            overwrite_link(path, &meta, staged)?
        } else {
            staged.persist(path).map_err(|err| err.error).context(WriteFileSnafu { path })?
        }
    } else {
        match staged.persist_noclobber(path) {
            Ok(file) => file,
            Err(err) if err.error.kind() == io::ErrorKind::AlreadyExists => {
                return ModifiedExternallySnafu { path }.fail();
            }
            Err(err) => return Err(err.error).context(WriteFileSnafu { path }),
        }
    };
    Ok(written.metadata().ok().as_ref().and_then(FileStamp::of))
}

fn same_file(before: &Metadata, after: &Metadata) -> bool {
    before.dev() == after.dev()
        && before.ino() == after.ino()
        && before.nlink() == after.nlink()
        && before.mode() == after.mode()
        && before.ctime() == after.ctime()
        && before.ctime_nsec() == after.ctime_nsec()
        && FileStamp::of(before) == FileStamp::of(after)
}

// Replacing a hard link would leave every other name pointing at the old contents.
fn overwrite_link(
    path: &Path,
    original: &Metadata,
    mut staged: NamedTempFile,
) -> Result<File, SaveBufferError> {
    let mut file =
        File::options().read(true).write(true).open(path).context(WriteFileSnafu { path })?;
    let mut backup = tempfile::Builder::new()
        .prefix(".keydo-")
        .suffix(".bck")
        .tempfile_in(path.parent().unwrap_or(Path::new(".")))
        .context(WriteFileSnafu { path })?;
    copy_contents(&mut file, backup.as_file_mut()).context(WriteFileSnafu { path })?;
    if !same_file(original, &file.metadata().context(WriteFileSnafu { path })?) {
        return ModifiedExternallySnafu { path }.fail();
    }
    if let Err(err) = copy_contents(staged.as_file_mut(), &mut file) {
        if let Err(source) = copy_contents(backup.as_file_mut(), &mut file) {
            backup.disable_cleanup(true);
            return Err(source).context(RestoreBackupSnafu { path, backup: backup.path() });
        }
        return Err(err).context(WriteFileSnafu { path });
    }
    Ok(file)
}

fn copy_contents(from: &mut File, to: &mut File) -> io::Result<()> {
    from.rewind()?;
    to.rewind()?;
    let bytes = io::copy(from, to)?;
    to.set_len(bytes)?;
    to.sync_all()
}

#[cfg(test)]
mod tests {
    use std::io::Write as _;
    use std::os::unix::fs::symlink;
    use std::sync::Arc;

    use tokio::sync::mpsc;

    use super::*;
    use crate::buffer::core::Buffer;
    use crate::buffer::core::BufferSource;
    use crate::dispatch::DispatchMessage;
    use crate::dispatch::DispatchSink;
    use crate::event::AnyEvent;
    use crate::notification::NotificationLevel;
    use crate::syntax::LanguageRegistry;
    use crate::test::runtime::Recorder;
    use crate::transaction::Transaction;

    /// Every Unicode line break, plus CR and CRLF, with content around them.
    const EXOTIC: &[u8] =
        b"lf\nvt\x0Bff\x0Ccr\rcrlf\r\nnel\xC2\x85ls\xE2\x80\xA8ps\xE2\x80\xA9end\n";

    fn load(bytes: &[u8]) -> (Buffer, std::path::PathBuf, tempfile::TempDir) {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("exotic.txt");
        let mut f = std::fs::File::create(&path).expect("create");
        f.write_all(bytes).expect("write");
        f.sync_all().expect("sync");
        let buffer =
            Buffer::builder().from_file(path.clone()).build().expect("load buffer from file");
        (buffer, path, dir)
    }

    #[test]
    fn saving_a_utf16_file_keeps_the_bom_and_character_encoding() {
        for bytes in [b"\xff\xfe\x41\x00\x4c\x75\x0a\x00", b"\xfe\xff\x00\x41\x75\x4c\x00\x0a"] {
            let (buffer, path, _dir) = load(bytes);
            assert_eq!(buffer.rope, "A界\n");
            write_snapshot(
                &Basis::of(&buffer).unwrap(),
                &buffer.rope,
                buffer.encoding,
                buffer.has_bom,
            )
            .unwrap();
            assert_eq!(fs::read(path).unwrap(), bytes);
        }
    }

    #[test]
    fn failed_encoding_preserves_the_original_and_removes_the_temporary_file() {
        let (buffer, path, dir) = load(b"original");
        let error = write_snapshot(
            &Basis::of(&buffer).unwrap(),
            &Rope::from_str("unrepresentable 界"),
            encoding::WINDOWS_1252,
            false,
        )
        .unwrap_err();
        assert!(
            matches!(error, SaveBufferError::WriteFile { source, .. } if source.kind() == io::ErrorKind::InvalidData)
        );
        assert_eq!(fs::read(path).unwrap(), b"original");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn a_new_document_does_not_replace_a_file_created_elsewhere() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("new.txt");
        let buffer = Buffer::builder().from_file(path.clone()).build().unwrap();
        let basis = Basis::of(&buffer).unwrap();
        fs::write(&path, b"another process").unwrap();
        let result = write_snapshot(&basis, &buffer.rope, buffer.encoding, buffer.has_bom);
        assert!(matches!(result, Err(SaveBufferError::ModifiedExternally { .. })));
        assert_eq!(fs::read(path).unwrap(), b"another process");
    }

    #[test]
    fn atomic_replacement_preserves_permissions_and_symlinks() {
        let (_buffer, path, dir) = load(b"original");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
        let link = dir.path().join("link");
        symlink(path.file_name().unwrap(), &link).unwrap();
        let buffer = Buffer::builder().from_file(link.clone()).build().unwrap();
        let original = File::open(&path).unwrap();
        write_snapshot(
            &Basis::of(&buffer).unwrap(),
            &Rope::from_str("saved"),
            buffer.encoding,
            false,
        )
        .unwrap();
        let meta = fs::metadata(&path).unwrap();
        assert_ne!(original.metadata().unwrap().ino(), meta.ino());
        assert_eq!(meta.mode() & 0o777, 0o700);
        assert!(link.is_symlink());
        assert_eq!(fs::read(link).unwrap(), b"saved");
    }

    #[test]
    fn saving_through_hard_links_preserves_both_names_and_truncates_old_bytes() {
        let (buffer, path, dir) = load(b"long original");
        let link = dir.path().join("link");
        fs::hard_link(&path, &link).unwrap();
        write_snapshot(
            &Basis::of(&buffer).unwrap(),
            &Rope::from_str("short"),
            buffer.encoding,
            false,
        )
        .unwrap();
        assert_eq!(fs::metadata(&path).unwrap().ino(), fs::metadata(&link).unwrap().ino());
        assert_eq!(fs::read(link).unwrap(), b"short");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);
    }

    #[test]
    fn loading_preserves_bytes_exactly() {
        let (buffer, _path, _dir) = load(EXOTIC);
        assert_eq!(
            buffer.rope.to_string().as_bytes(),
            EXOTIC,
            "rope contents must equal the file byte-for-byte"
        );
    }

    struct Events(mpsc::UnboundedSender<AnyEvent>);

    impl DispatchSink for Events {
        fn dispatch(&self, message: DispatchMessage) {
            let DispatchMessage::Event(event) = message else { panic!("unexpected {message:?}") };
            self.0.send(event).unwrap();
        }
    }

    fn request_save(buffer: &SharedBuffer) -> mpsc::UnboundedReceiver<AnyEvent> {
        let (tx, rx) = mpsc::unbounded_channel();
        save_buffer(buffer.clone(), DispatchBus::new(Arc::new(Events(tx))));
        rx
    }

    fn insert(buffer: &SharedBuffer, text: &str) {
        let mut buffer = buffer.write();
        let txn = Transaction::change(&buffer.rope, [(0, 0, Some(text.into()))].into_iter());
        let base = buffer.history.mutation_epoch();
        buffer.apply(txn.changes(), base, &LanguageRegistry::default()).expect("edit");
    }

    #[test]
    fn a_synchronous_save_supersedes_an_older_queued_write() {
        let runtime =
            tokio::runtime::Builder::new_current_thread().max_blocking_threads(1).build().unwrap();
        // Hold the only worker until the newer revision is on disk.
        let (release, wait) = std::sync::mpsc::channel::<()>();
        runtime.spawn_blocking(move || wait.recv());
        runtime.block_on(async {
            let (buffer, path, _dir) = load(b"a");
            let id = buffer.id;
            let buffer = SharedBuffer::new(buffer);
            insert(&buffer, "b");
            let mut queued = request_save(&buffer);
            insert(&buffer, "c");
            let events = Arc::new(Recorder::default());
            save_buffer_sync(&buffer, &DispatchBus::new(events.clone())).unwrap();
            assert_eq!(fs::read(&path).unwrap(), b"cba");
            assert_eq!(events.take_events::<BufferSaved>(), [id]);
            assert!(!buffer.read().is_modified());
            drop(release);
            assert!(queued.recv().await.is_none());
            assert_eq!(fs::read(&path).unwrap(), b"cba");
        });
    }

    #[test]
    fn synchronous_save_returns_errors_without_dispatching_or_marking_saved() {
        let events = Arc::new(Recorder::default());
        let dispatch = DispatchBus::new(events.clone());
        let scratch = SharedBuffer::new(Buffer::builder().scratch("scratch").build().unwrap());
        assert!(matches!(save_buffer_sync(&scratch, &dispatch), Err(SaveBufferError::NoPath)));

        let (buffer, path, _dir) = load(b"original");
        let partial =
            Buffer::builder().from_file(path.clone()).with_line_range(0..1).build().unwrap();
        assert!(matches!(
            save_buffer_sync(&SharedBuffer::new(partial), &dispatch),
            Err(SaveBufferError::PartialFile)
        ));
        let buffer = SharedBuffer::new(buffer);
        insert(&buffer, "edit");
        fs::write(&path, b"changed outside").unwrap();
        assert!(matches!(
            save_buffer_sync(&buffer, &dispatch),
            Err(SaveBufferError::ModifiedExternally { .. })
        ));
        assert_eq!(fs::read(path).unwrap(), b"changed outside");
        assert!(buffer.read().is_modified());
        assert!(events.take().is_empty());
    }

    #[tokio::test]
    async fn a_save_leaves_the_buffer_unmodified() {
        let (buffer, _path, _dir) = load(b"a\n");
        let id = buffer.id;
        let buffer = SharedBuffer::new(buffer);
        insert(&buffer, "b");
        assert!(buffer.read().is_modified());

        let mut events = request_save(&buffer);
        let saved = events.recv().await.unwrap().into_payload::<BufferSaved>().unwrap();

        assert_eq!(saved, id);
        assert!(!buffer.read().is_modified());
        assert!(events.recv().await.is_none());
    }

    #[tokio::test]
    async fn a_save_writes_the_text_as_it_was_when_asked_for() {
        let (buffer, path, _dir) = load(b"a\n");
        let saving = buffer.saving();
        let buffer = SharedBuffer::new(buffer);
        let mut events = {
            let _held = saving.try_lock().expect("free");
            insert(&buffer, "b");
            let events = request_save(&buffer);
            insert(&buffer, "c");
            events
        };

        assert!(events.recv().await.unwrap().is::<BufferSaved>());
        assert_eq!(fs::read(path).unwrap(), b"ba\n");
        assert!(buffer.read().is_modified(), "the later edit is still unsaved");
    }

    #[tokio::test]
    async fn a_save_of_part_of_a_file_leaves_the_file_alone() {
        let (_, path, _dir) = load(b"a\nb\nc\n");
        let buffer =
            Buffer::builder().from_file(path.clone()).with_line_range(0..1).build().expect("load");
        let buffer = SharedBuffer::new(buffer);
        insert(&buffer, "x");

        let mut events = request_save(&buffer);
        let error = events.recv().await.unwrap().into_payload::<UserNotification>().unwrap();
        assert_eq!(error.level, NotificationLevel::Error);
        assert!(error.message.contains("only part of the file"));
        assert!(events.recv().await.is_none());
        assert_eq!(fs::read(path).unwrap(), b"a\nb\nc\n");
        assert!(buffer.read().is_modified());
    }

    #[tokio::test]
    async fn a_queued_save_is_cancelled_if_the_buffer_changes_files() {
        let (buffer, path, _dir) = load(b"original");
        let saving = buffer.saving();
        let buffer = SharedBuffer::new(buffer);
        insert(&buffer, "x");
        let mut events = {
            let _held = saving.try_lock().expect("free");
            let events = request_save(&buffer);
            buffer.write().source = BufferSource::Memory { name: "scratch".into() };
            events
        };

        let error = events.recv().await.unwrap().into_payload::<UserNotification>().unwrap();
        assert_eq!(error.level, NotificationLevel::Error);
        assert!(error.message.contains("no longer holds the original document"));
        assert!(events.recv().await.is_none());
        assert_eq!(fs::read(path).unwrap(), b"original");
        assert!(buffer.read().is_modified());
    }

    #[tokio::test]
    async fn a_write_failure_notifies_the_user_and_keeps_the_buffer_modified() {
        let (buffer, path, _dir) = load(b"original");
        let buffer = SharedBuffer::new(buffer);
        insert(&buffer, "x");
        fs::write(&path, "external change").unwrap();

        let mut events = request_save(&buffer);
        let error = events.recv().await.unwrap().into_payload::<UserNotification>().unwrap();
        assert_eq!(error.level, NotificationLevel::Error);
        assert!(error.message.contains("modified by an external process"));
        assert!(events.recv().await.is_none());
        assert_eq!(fs::read(path).unwrap(), b"external change");
        assert!(buffer.read().is_modified());
    }

    #[test]
    fn a_save_over_a_rewrite_in_the_same_clock_tick_is_refused() {
        let (buffer, path, _dir) = load(b"a\n");
        let loaded = std::fs::metadata(&path).and_then(|meta| meta.modified()).expect("mtime");
        std::fs::write(&path, b"longer\n").expect("rewrite");
        let file = std::fs::File::options().write(true).open(&path).expect("open");
        file.set_modified(loaded).expect("same tick");

        let saved = write_snapshot(
            &Basis::of(&buffer).unwrap(),
            &Rope::from_str("b\n"),
            buffer.encoding,
            buffer.has_bom,
        );

        assert!(matches!(saved, Err(SaveBufferError::ModifiedExternally { .. })), "{saved:?}");
        assert_eq!(std::fs::read(&path).expect("read"), b"longer\n", "the rewrite survives");
    }

    #[tokio::test]
    async fn queued_saves_leave_the_latest_requested_snapshot_on_disk() {
        let (buffer, path, _dir) = load(b"a\n");
        let saving = buffer.saving();
        let buffer = SharedBuffer::new(buffer);
        let (mut first, mut last) = {
            let _held = saving.try_lock().expect("free");
            insert(&buffer, "b");
            let first = request_save(&buffer);
            insert(&buffer, "c");
            let last = request_save(&buffer);
            insert(&buffer, "d");
            assert_eq!(fs::read(&path).unwrap(), b"a\n");
            (first, last)
        };

        if let Some(event) = first.recv().await {
            assert!(event.is::<BufferSaved>());
        }
        assert!(last.recv().await.unwrap().is::<BufferSaved>());
        assert_eq!(fs::read(path).unwrap(), b"cba\n");
        assert!(buffer.read().is_modified());
    }

    #[test]
    fn save_round_trips_every_line_break_byte_for_byte() {
        let (buffer, path, _dir) = load(EXOTIC);
        write_snapshot(&Basis::of(&buffer).unwrap(), &buffer.rope, buffer.encoding, buffer.has_bom)
            .unwrap();

        let after = std::fs::read(&path).expect("read back");
        assert_eq!(
            after,
            EXOTIC,
            "saved bytes must be identical to the loaded bytes\n  before: {:?}\n  after:  {:?}",
            String::from_utf8_lossy(EXOTIC),
            String::from_utf8_lossy(&after)
        );
    }
}
