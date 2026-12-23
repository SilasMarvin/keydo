use std::fs;
use std::fs::File;
use std::fs::Metadata;
use std::io;
use std::io::Seek;
use std::os::unix::fs::MetadataExt;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;

use encoding_rs as encoding;
use ropey::Rope;
use snafu::OptionExt;
use snafu::ResultExt;
use snafu::Snafu;
use tempfile::NamedTempFile;

use crate::action::invocation::ActionInvocation;
use crate::buffer::core::Buffer;
use crate::buffer::disk::Basis;
use crate::buffer::disk::FileStamp;
use crate::buffer::disk::QueuedSave;
use crate::buffer::disk::Snapshot;
use crate::buffer::disk::destination;
use crate::buffer::events::BufferSaved;
use crate::buffer::events::SavedFile;
use crate::buffer::shared::BufferMut;
use crate::buffer::shared::SharedBuffer;
use crate::config::EditorConfig;
use crate::context::CtxMut;
use crate::context::CtxScope;
use crate::dispatch::DispatchBus;
use crate::formatting::Purpose;
use crate::formatting::jobs;
use crate::formatting::jobs::FormatJob;
use crate::notification::Notification;
use crate::notification::UserNotification;
use crate::syntax::LanguageRegistry;
use crate::window::WindowId;

pub(crate) mod cleanup;
mod encode;
mod group;
pub(crate) mod pending;
pub(crate) mod target;

pub(crate) use group::AfterWrite;
use group::SaveGroup;
use pending::SaveJob;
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

    #[snafu(display("The file was reloaded from disk before it was written"))]
    #[non_exhaustive]
    Reloaded,

    #[snafu(display("Could not restore {path:?}: {source}. Original contents kept at {backup:?}"))]
    #[non_exhaustive]
    RestoreBackup { path: PathBuf, backup: PathBuf, source: io::Error },
}

/// An action to run in a window once a save has written its file.
#[derive(Debug, Clone)]
pub struct AfterSave {
    window_id: WindowId,
    invocation: ActionInvocation,
}

impl AfterSave {
    pub fn new(window_id: WindowId, invocation: ActionInvocation) -> Self {
        Self { window_id, invocation }
    }

    fn send(self, dispatch: &DispatchBus) {
        dispatch.dispatch_invocation_in(self.window_id, self.invocation);
    }
}

/// Saves `buffer`'s whole file in the background, then runs `then`.
///
/// With format-on-save on and a formatter for the buffer's language, first asks the formatter
/// and waits for its answer; the request carries the text as it is now, and later edits stay
/// unsaved. The format and the whitespace cleanups [`format_config`] asks for land as one undo
/// step, and the save writes the text as it then stands. When the formatter fails or times out,
/// the save writes the text cleaned up but not formatted; when the buffer has moved past the text
/// by the answer, it writes that text as it was, without the cleanups either. Either way it says
/// why in a [`UserNotification`], and `then` still runs.
///
/// A newer save of the buffer replaces this one if it has yet to start writing, and runs `then`
/// after its own write; a newer save of the same text waits for this one's format instead. A save
/// while a [`request_format`] of the same text is pending waits for it and writes its result,
/// format-on-save or not; one of edited text cancels it with a notification. Once the file is
/// written, sends [`BufferSaved`] and then `then`. A failed write sends a [`UserNotification`]
/// instead and drops `then`, as does a reload that discards the queued text. A buffer without a
/// file is left alone.
///
/// [`format_config`]: crate::buffer::core::Buffer::format_config
/// [`request_format`]: crate::formatting::request_format
pub fn request_save<S: CtxScope>(
    buffer: &SharedBuffer,
    then: Option<AfterSave>,
    ctx: &mut CtxMut<'_, S>,
) {
    save(buffer, AfterWrite::alone(then), ctx);
}

/// Saves each of `buffers` as [`request_save`] does, and reports them in one
/// [`UserNotification`] once every write is done or has failed, rather than one per file.
/// Buffers without a file are left out, as [`request_save`] leaves them alone.
pub fn request_save_all<S: CtxScope>(buffers: Vec<SharedBuffer>, ctx: &mut CtxMut<'_, S>) {
    let (buffers, names): (Vec<_>, Vec<_>) = buffers
        .into_iter()
        .filter_map(|buffer| {
            let name = buffer.read().source.path().map(file_name)?;
            Some((buffer, name))
        })
        .unzip();
    if buffers.is_empty() {
        return;
    }
    let afters = SaveGroup::of(names, ctx.dispatch().clone());
    for (buffer, after) in buffers.iter().zip(afters) {
        save(buffer, after, ctx);
    }
}

fn save<S: CtxScope>(buffer: &SharedBuffer, after: AfterWrite, ctx: &mut CtxMut<'_, S>) {
    // A Save As waiting for its formatter goes first, so this save is of its new path.
    pending::flush_destination(buffer, ctx);
    let mut guard = buffer.write();
    match saveable(&guard) {
        Ok(true) => {}
        Ok(false) => return,
        Err(err) => {
            drop(guard);
            return after.failed(err, ctx.dispatch());
        }
    }
    let editor = &ctx.config().editor;
    let runtime = ctx.runtime();
    let format = guard.format_config(editor);
    let Err(after) = pending::join(&mut guard, after, &format, ctx.dispatch()) else { return };
    let language = guard.language.as_ref().map(|state| Arc::clone(&state.config));
    let formatters = format.on_save.then(|| runtime.formatters().of(language.as_deref()));
    match (language, formatters.filter(|formatters| !formatters.is_empty())) {
        (Some(language), Some(formatters)) => {
            let (mut queued, _) = take_queued(&mut guard);
            queued.merge(after);
            let path = guard.source.path().map(Path::to_owned);
            let root = ctx.root_of(path.as_deref());
            let line_ending = guard.line_ending;
            let request = jobs::request_for(&guard, path, language, line_ending, editor, root);
            let save = SaveJob {
                snapshot: Snapshot::take(&mut guard),
                format: format.clone(),
                line_ending,
                after: queued,
                destination: None,
                dispatch: ctx.dispatch().clone(),
            };
            let purpose = Purpose::Save(Box::new(save));
            let job = FormatJob::new(&guard, request, &formatters, format.timeout, purpose);
            jobs::start(buffer, guard, job, &ctx.buffers().0.formatting);
        }
        _ => {
            drop(guard);
            queue_save(buffer, after, editor, runtime.languages(), ctx.dispatch().clone());
        }
    }
}

/// Cleans up `buffer` and queues the result for a worker to write.
fn queue_save(
    buffer: &SharedBuffer,
    after: AfterWrite,
    editor: &EditorConfig,
    languages: &LanguageRegistry,
    dispatch: DispatchBus,
) {
    let mut guard = buffer.write();
    match saveable(&guard) {
        Ok(true) => {}
        Ok(false) => return,
        Err(err) => {
            drop(guard);
            return after.failed(err, &dispatch);
        }
    }
    let format = guard.format_config(editor);
    let line_ending = guard.line_ending;
    cleanup::clean_up(&mut guard, &format, line_ending, languages);
    let snapshot = Snapshot::take(&mut guard);
    let (mut queued, waiting) = take_queued(&mut guard);
    queued.merge(after);
    queue_write(buffer, guard, snapshot, dispatch, queued, waiting);
}

/// Whether `buffer` can be saved: `Ok(false)` for a buffer without a file, which is skipped.
fn saveable(buffer: &Buffer) -> Result<bool, SaveBufferError> {
    if buffer.source.path().is_none() {
        tracing::warn!("Skipping save for non-file buffer {}", buffer.id);
        return Ok(false);
    }
    if !buffer.holds_whole_file() {
        return PartialFileSnafu.fail();
    }
    Ok(true)
}

/// Takes what the buffer's queued save would have run once written, and whether a worker is
/// waiting to write it; that worker finds nothing once this is taken.
pub(crate) fn take_queued(buffer: &mut Buffer) -> (AfterWrite, bool) {
    match buffer.queued_save.take() {
        Some(queued) => (queued.after, true),
        None => (AfterWrite::default(), false),
    }
}

/// The name to tell the user a file by.
pub(crate) fn file_name(path: &Path) -> String {
    path.file_name()
        .map_or_else(|| path.display().to_string(), |name| name.to_string_lossy().into())
}

/// Writes `buffer`'s queued save, if any, here and now rather than on a worker, as a stopping
/// server must: its runtime drops worker tasks that have yet to start.
pub(crate) fn write_now(buffer: &SharedBuffer) {
    let saving = buffer.read().saving();
    let _writing = saving.lock();
    write_queued(buffer);
}

/// Queues `snapshot` for a worker to write, spawning one unless `waiting` says one waits.
pub(crate) fn queue_write(
    buffer: &SharedBuffer,
    mut guard: BufferMut<'_>,
    snapshot: Snapshot,
    dispatch: DispatchBus,
    after: AfterWrite,
    waiting: bool,
) {
    guard.queued_save = Some(Box::new(QueuedSave { snapshot, dispatch, after }));
    // The worker already waiting for the lock writes the newer snapshot.
    if waiting {
        return;
    }
    let saving = guard.saving();
    drop(guard);
    let buffer = buffer.clone();
    tokio::task::spawn_blocking(move || {
        let _saving = saving.lock();
        write_queued(&buffer);
    });
}

fn write_current(
    buffer: &SharedBuffer,
    basis: Basis,
    snapshot: Snapshot,
) -> Result<SavedFile, SaveBufferError> {
    let stamp = write_snapshot(&basis, &snapshot.text, snapshot.encoding, snapshot.has_bom)?;
    let mut guard = buffer.write();
    if guard.source_generation() != snapshot.source_generation {
        return SourceChangedSnafu.fail();
    }
    snapshot.mark_saved(&mut guard, stamp);
    SavedFile::of(&guard).context(SourceChangedSnafu)
}

// The worker and Save As take the same lock before claiming a queued snapshot.
pub(crate) fn write_queued(buffer: &SharedBuffer) {
    let (QueuedSave { snapshot, dispatch, after }, basis) = {
        let mut guard = buffer.write();
        let Some(queued) = guard.queued_save.take() else { return };
        // Take the file stamp after the preceding write, in the same borrow as the request.
        let basis = Basis::of(&guard)
            .filter(|_| guard.source_generation() == queued.snapshot.source_generation);
        (*queued, basis)
    };
    let result =
        basis.context(SourceChangedSnafu).and_then(|basis| write_current(buffer, basis, snapshot));
    match result {
        Ok(saved) => {
            dispatch.dispatch_event::<BufferSaved>(saved);
            after.succeeded(&dispatch);
        }
        Err(err) => after.failed(err, &dispatch),
    }
}

fn failed(dispatch: &DispatchBus, err: &SaveBufferError) {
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

    use clap::Parser;
    use serde::Deserialize;
    use serde::Serialize;
    use tokio::sync::mpsc;

    use super::*;
    use crate::action::Action;
    use crate::action::ClapParams;
    use crate::action::PluginTarget;
    use crate::buffer::core::Buffer;
    use crate::buffer::core::BufferSource;
    use crate::config::FormatConfig;
    use crate::dispatch::DispatchMessage;
    use crate::dispatch::DispatchSink;
    use crate::event::AnyEvent;
    use crate::formatting::plumbing;
    use crate::line_ending::LineEnding;
    use crate::notification::NotificationLevel;
    use crate::plugin::Plugin;
    use crate::test::runtime;
    use crate::test::runtime::Recorder;
    use crate::test::runtime::Stage;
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

    fn save_with(buffer: &SharedBuffer, then: Option<AfterSave>, dispatch: DispatchBus) {
        let languages = LanguageRegistry::default();
        queue_save(buffer, AfterWrite::alone(then), &EditorConfig::default(), &languages, dispatch);
    }

    fn save(buffer: &SharedBuffer) -> mpsc::UnboundedReceiver<AnyEvent> {
        save_formatted(buffer, FormatConfig::default())
    }

    fn save_formatted(
        buffer: &SharedBuffer,
        format: FormatConfig,
    ) -> mpsc::UnboundedReceiver<AnyEvent> {
        let (tx, rx) = mpsc::unbounded_channel();
        let editor = EditorConfig { format, ..EditorConfig::default() };
        let dispatch = DispatchBus::new(Arc::new(Events(tx)));
        queue_save(
            buffer,
            AfterWrite::alone(None),
            &editor,
            &LanguageRegistry::default(),
            dispatch,
        );
        rx
    }

    fn cleanups() -> FormatConfig {
        FormatConfig {
            trim_trailing_whitespace: true,
            insert_final_newline: true,
            ..FormatConfig::default()
        }
    }

    struct Owner;

    impl Plugin for Owner {
        type Requires = ();
    }

    #[derive(Debug, Default, Parser, Serialize, Deserialize)]
    struct Step {
        n: u32,
    }

    struct Then;

    impl Action for Then {
        const ID: &'static str = "test.save.then";
        const TITLE: &'static str = "Then";
        const DESCRIPTION: &'static str = "Runs after a save.";
        const CATEGORY: &'static str = "test";
        type Params = ClapParams<Step>;
        type Target = PluginTarget<Owner>;
    }

    fn then(n: u32) -> Option<AfterSave> {
        Some(AfterSave::new(1, ActionInvocation::of::<Then>(Step { n })))
    }

    fn steps(recorder: &Recorder) -> Vec<u32> {
        recorder.take_actions_of::<Then>().iter().map(|step| step.n).collect()
    }

    /// Reads the file as each action is dispatched.
    struct ReadOnAction {
        path: PathBuf,
        read: parking_lot::Mutex<Vec<Vec<u8>>>,
    }

    impl DispatchSink for ReadOnAction {
        fn dispatch(&self, message: DispatchMessage) {
            if let DispatchMessage::Action { .. } = message {
                self.read.lock().push(fs::read(&self.path).unwrap());
            }
        }
    }

    fn insert(buffer: &SharedBuffer, text: &str) {
        let mut buffer = buffer.write();
        let txn = Transaction::change(&buffer.rope, [(0, 0, Some(text.into()))].into_iter());
        let base = buffer.history.mutation_epoch();
        buffer.apply(txn.changes(), base, &LanguageRegistry::default()).expect("edit");
    }

    // Hold the sole worker during the test, then join all queued writes before returning.
    fn with_worker_held(test: impl FnOnce()) {
        let runtime =
            tokio::runtime::Builder::new_current_thread().max_blocking_threads(1).build().unwrap();
        let (_release, wait) = std::sync::mpsc::channel::<()>();
        runtime.spawn_blocking(move || wait.recv());
        let _entered = runtime.enter();
        test();
    }

    #[test]
    fn a_continuation_runs_once_the_file_is_written() {
        let (buffer, path, _dir) = load(b"a");
        let buffer = SharedBuffer::new(buffer);
        let sink = Arc::new(ReadOnAction { path: path.clone(), read: Default::default() });
        with_worker_held(|| {
            insert(&buffer, "b");
            save_with(&buffer, then(1), DispatchBus::new(sink.clone()));
        });
        assert_eq!(*sink.read.lock(), [b"ba".to_vec()]);
    }

    #[test]
    fn a_newer_save_replaces_a_queued_one_and_runs_both_continuations() {
        let (buffer, path, _dir) = load(b"a");
        let buffer = SharedBuffer::new(buffer);
        let events = Arc::new(Recorder::default());
        let dispatch = DispatchBus::new(events.clone());
        with_worker_held(|| {
            insert(&buffer, "b");
            save_with(&buffer, then(1), dispatch.clone());
            insert(&buffer, "c");
            save_with(&buffer, then(2), dispatch.clone());
            assert_eq!(fs::read(&path).unwrap(), b"a");
        });
        assert_eq!(fs::read(path).unwrap(), b"cba");
        assert_eq!(events.take_events::<BufferSaved>(), [SavedFile::of(&buffer.read()).unwrap()]);
        assert_eq!(steps(&events), [1, 2]);
        assert!(!buffer.read().is_modified());
    }

    #[test]
    fn a_failed_save_reports_the_error_and_drops_its_continuation() {
        let (buffer, path, _dir) = load(b"a");
        let buffer = SharedBuffer::new(buffer);
        insert(&buffer, "b");
        fs::write(&path, b"external").unwrap();
        let events = Arc::new(Recorder::default());
        with_worker_held(|| save_with(&buffer, then(1), DispatchBus::new(events.clone())));
        let errors = events.take_events::<UserNotification>();
        assert_eq!(errors.len(), 1);
        assert!(errors[0].message.contains("modified by an external process"));
        assert!(steps(&events).is_empty());
        assert!(events.take().is_empty());
        assert!(buffer.read().is_modified());
    }

    #[test]
    fn a_failed_newer_save_drops_the_continuations_it_took_over() {
        let (buffer, path, _dir) = load(b"a");
        let buffer = SharedBuffer::new(buffer);
        let events = Arc::new(Recorder::default());
        let dispatch = DispatchBus::new(events.clone());
        with_worker_held(|| {
            insert(&buffer, "b");
            save_with(&buffer, then(1), dispatch.clone());
            insert(&buffer, "c");
            save_with(&buffer, then(2), dispatch.clone());
            fs::write(&path, b"external").unwrap();
        });
        assert_eq!(events.take_events::<UserNotification>().len(), 1);
        assert!(events.take_events::<BufferSaved>().is_empty());
        assert!(steps(&events).is_empty());
        assert_eq!(fs::read(path).unwrap(), b"external");
    }

    #[test]
    fn a_reload_drops_a_queued_save_and_its_continuation_with_a_notice() {
        let (buffer, path, _dir) = load(b"a");
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let buffer = SharedBuffer::new(buffer);
        let events = Arc::new(Recorder::default());
        with_worker_held(|| {
            insert(&buffer, "b");
            save_with(&buffer, then(1), DispatchBus::new(events.clone()));
            fs::write(&path, b"external").unwrap();
            buffer.write().refresh_from_disk(&LanguageRegistry::default()).unwrap();
        });
        let notified = events.take_events::<UserNotification>();
        assert_eq!(notified.len(), 1);
        assert_eq!(notified[0].message, format!("Not saved: {name} was reloaded from disk"));
        assert!(events.take().is_empty(), "not saved");
        assert!(steps(&events).is_empty());
        assert_eq!(fs::read(path).unwrap(), b"external");
    }

    #[test]
    fn shutting_down_writes_a_queued_save_on_the_loop_and_runs_nothing() {
        let (buffer, path, _dir) = load(b"a");
        let id = buffer.id;
        let events = Arc::new(Recorder::default());
        let mut stage = Stage::new(runtime::env(EditorConfig::default()), buffer, events.clone());
        let buffer = stage.env().buffers().get(id).unwrap();
        with_worker_held(|| {
            insert(&buffer, "b");
            save_with(&buffer, then(1), DispatchBus::new(events.clone()));
            stage.handle_windowless(plumbing::flush_all);
            // Checked while the worker that would have written it is still waiting to start.
            assert_eq!(fs::read(&path).unwrap(), b"ba");
        });
        assert!(!buffer.read().is_modified());
        assert!(steps(&events).is_empty(), "no continuation");
    }

    #[test]
    fn a_buffer_without_a_file_saves_nothing_and_runs_nothing() {
        let events = Arc::new(Recorder::default());
        let scratch = SharedBuffer::new(Buffer::builder().scratch("scratch").build().unwrap());
        insert(&scratch, "text");
        save_with(&scratch, then(1), DispatchBus::new(events.clone()));
        assert!(events.take().is_empty());
        assert!(events.take_actions().is_empty());
        assert!(scratch.read().is_modified());
    }

    #[tokio::test]
    async fn cleanups_keep_crlf_and_one_undo_takes_them_back() {
        let (buffer, path, _dir) = load(b"a \t\r\nb\r\n  \r\nc  ");
        let buffer = SharedBuffer::new(buffer);
        assert_eq!(buffer.read().line_ending(), LineEnding::Crlf);
        let mut events = save_formatted(&buffer, cleanups());
        assert!(events.recv().await.unwrap().is::<BufferSaved>());
        assert_eq!(fs::read(&path).unwrap(), b"a\r\nb\r\n\r\nc\r\n");
        assert!(!buffer.read().is_modified());

        let mut buffer = buffer.write();
        buffer.undo(1, &LanguageRegistry::default()).expect("the cleanup undoes");
        assert_eq!(buffer.rope.to_string(), "a \t\r\nb\r\n  \r\nc  ");
        assert!(buffer.undo(1, &LanguageRegistry::default()).is_none(), "one step");
    }

    #[tokio::test]
    async fn clean_text_saves_without_a_cleanup_revision() {
        let (buffer, path, _dir) = load(b"a\n");
        let buffer = SharedBuffer::new(buffer);
        insert(&buffer, "b");
        let epoch = buffer.read().history.mutation_epoch();
        let mut events = save_formatted(&buffer, cleanups());
        assert!(events.recv().await.unwrap().is::<BufferSaved>());
        assert_eq!(fs::read(path).unwrap(), b"ba\n");
        assert_eq!(buffer.read().history.mutation_epoch(), epoch);
        assert!(!buffer.read().is_modified());
    }

    #[tokio::test]
    async fn the_cleanup_is_in_the_snapshot_and_later_edits_stay_unsaved() {
        let (buffer, path, _dir) = load(b"a");
        let saving = buffer.saving();
        let buffer = SharedBuffer::new(buffer);
        let mut events = {
            let _held = saving.try_lock().expect("free");
            insert(&buffer, "b ");
            let events = save_formatted(&buffer, cleanups());
            insert(&buffer, "c ");
            events
        };
        assert!(events.recv().await.unwrap().is::<BufferSaved>());
        assert_eq!(fs::read(path).unwrap(), b"b a\n");
        assert!(buffer.read().is_modified());
    }

    #[test]
    fn save_as_preserves_a_queued_save_to_the_previous_file() {
        let (buffer, path, dir) = load(b"a");
        let new_path = dir.path().join("copy");
        let id = buffer.id;
        let events = Arc::new(Recorder::default());
        let mut stage = Stage::new(runtime::env(EditorConfig::default()), buffer, events.clone());
        let buffer = stage.env().buffers().get(id).unwrap();
        with_worker_held(|| {
            insert(&buffer, "b");
            save_with(&buffer, None, DispatchBus::new(events.clone()));
            insert(&buffer, "c");
            stage.handle_windowless(|ctx| {
                SaveTarget::prepare(ctx.buffers(), id, new_path.clone())
                    .unwrap()
                    .save(None, ctx)
                    .unwrap();
            });
            assert_eq!(fs::read(&path).unwrap(), b"ba");
            assert_eq!(fs::read(&new_path).unwrap(), b"cba");
        });
        let saved = events.take_events::<BufferSaved>();
        assert_eq!(saved.len(), 2);
        assert_eq!(saved[0].path, path);
        assert!(!saved[0].is_current(&buffer.read()));
        assert_eq!(saved[1].path, new_path);
        assert!(saved[1].is_current(&buffer.read()));
        assert!(!buffer.read().is_modified());
    }

    #[test]
    fn a_reload_discards_queued_text_before_save_as() {
        let (buffer, path, dir) = load(b"a");
        let new_path = dir.path().join("copy");
        let id = buffer.id;
        let events = Arc::new(Recorder::default());
        let mut stage = Stage::new(runtime::env(EditorConfig::default()), buffer, events.clone());
        let buffer = stage.env().buffers().get(id).unwrap();
        with_worker_held(|| {
            insert(&buffer, "b");
            save_with(&buffer, None, DispatchBus::new(events.clone()));
            fs::write(&path, b"external").unwrap();
            buffer.write().refresh_from_disk(&LanguageRegistry::default()).unwrap();
            stage.handle_windowless(|ctx| {
                SaveTarget::prepare(ctx.buffers(), id, new_path.clone())
                    .unwrap()
                    .save(None, ctx)
                    .unwrap();
            });
        });
        assert_eq!(fs::read(path).unwrap(), b"external");
        assert_eq!(fs::read(new_path).unwrap(), b"external");
        assert_eq!(events.take_events::<BufferSaved>(), [SavedFile::of(&buffer.read()).unwrap()]);
    }

    #[tokio::test]
    async fn a_save_leaves_the_buffer_unmodified() {
        let (buffer, _path, _dir) = load(b"a\n");
        let id = buffer.id;
        let buffer = SharedBuffer::new(buffer);
        insert(&buffer, "b");
        assert!(buffer.read().is_modified());

        let mut events = save(&buffer);
        let saved = events.recv().await.unwrap().into_payload::<BufferSaved>().unwrap();

        assert_eq!(saved.buffer_id, id);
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
            let events = save(&buffer);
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

        let mut events = save(&buffer);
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
            let events = save(&buffer);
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

        let mut events = save(&buffer);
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
            let first = save(&buffer);
            insert(&buffer, "c");
            let last = save(&buffer);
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
