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
use keydo_stdx::error::with_causes;
use keydo_types::WindowId;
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
use crate::buffer::shared::SharedBuffer;
use crate::buffer::store::BufferStore;
use crate::config::EditorConfig;
use crate::config::FormatConfig;
use crate::context::CtxMut;
use crate::context::CtxScope;
use crate::dispatch::DispatchBus;
use crate::format;
use crate::notification::Notification;
use crate::notification::UserNotification;
use crate::syntax::LanguageRegistry;

pub(crate) mod cleanup;
mod encode;
mod target;

pub use target::SaveTarget;

/// Why a save could not finish. A condition leaves out the file it was found on, which
/// [`SaveFailed`] names; a failed write names it, as the operation it was.
#[derive(Debug, Snafu)]
#[non_exhaustive]
pub enum SaveBufferError {
    #[snafu(display("The buffer's original document has changed"))]
    #[non_exhaustive]
    SourceChanged,

    #[snafu(display("The buffer has no file path"))]
    #[non_exhaustive]
    NoPath,

    #[snafu(display("The buffer holds only part of the file"))]
    #[non_exhaustive]
    PartialFile,

    #[snafu(display("The file is already open in Keydo"))]
    #[non_exhaustive]
    AlreadyOpen { path: PathBuf },

    #[snafu(display("The file has more than one hard link, which Save As would overwrite"))]
    #[non_exhaustive]
    MultipleLinks { path: PathBuf },

    #[snafu(display("The file was modified by an external process"))]
    #[non_exhaustive]
    ModifiedExternally { path: PathBuf },

    #[snafu(display("The file is read only"))]
    #[non_exhaustive]
    ReadOnly { path: PathBuf },

    #[snafu(display("The path is not a regular file"))]
    #[non_exhaustive]
    IrregularFile { path: PathBuf },

    #[snafu(display("Could not save {path:?}"))]
    #[non_exhaustive]
    WriteFile { path: PathBuf, source: io::Error },

    /// Where the original contents are kept comes after why they could not be restored, so the
    /// io error is part of this message and not a cause.
    #[snafu(display(
        "Could not restore the original contents: {error}. They are kept at {backup:?}"
    ))]
    #[non_exhaustive]
    RestoreBackup { path: PathBuf, backup: PathBuf, error: io::Error },
}

impl SaveBufferError {
    /// The file the save acted on, which is the resolved target for a symlink.
    pub(crate) fn path(&self) -> Option<&Path> {
        match self {
            Self::SourceChanged | Self::NoPath | Self::PartialFile => None,
            Self::AlreadyOpen { path }
            | Self::MultipleLinks { path }
            | Self::ModifiedExternally { path }
            | Self::ReadOnly { path }
            | Self::IrregularFile { path }
            | Self::WriteFile { path, .. }
            | Self::RestoreBackup { path, .. } => Some(path),
        }
    }
}

/// A failed save as a person is told it: `Could not save` and the file acted on, alone when the
/// error names no file and none is given, then why, as in `Could not save "/a": Permission denied`.
#[derive(Debug)]
pub struct SaveFailed {
    path: Option<PathBuf>,
    error: SaveBufferError,
}

impl SaveFailed {
    /// `error`, naming the file it acted on, or `fallback` when it names none.
    pub fn new(error: SaveBufferError, fallback: Option<&Path>) -> Self {
        let path = error.path().or(fallback).map(Path::to_owned);
        Self { path, error }
    }
}

impl std::fmt::Display for SaveFailed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.path {
            Some(path) => write!(f, "Could not save {path:?}"),
            // Every condition without a file names the buffer itself.
            None => f.write_str("Could not save"),
        }
    }
}

impl std::error::Error for SaveFailed {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.error)
    }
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
/// With format-on-save on and a formatter named for the buffer's language, first has the text
/// formatted, with the cleanups, as one undo step. If the formatter fails or takes longer than
/// [`FormatConfig::timeout`], only the cleanups apply; if the text changed meanwhile, the text as
/// asked for is written. A second save while the first is formatting joins it, or takes it over
/// after an edit.
///
/// Otherwise first applies the whitespace cleanups [`format_config`] asks for, as one undo step,
/// and takes the text as it then stands; later edits stay unsaved. A newer save of the buffer
/// replaces this one if it has yet to start writing, and runs `then` after its own write.
///
/// Once the file is written, sends [`BufferSaved`] and then `then`. A failed write sends a
/// [`UserNotification`] instead and drops `then`, as does a reload that discards the queued text.
/// A buffer without a file is left alone.
///
/// [`format_config`]: crate::buffer::core::Buffer::format_config
pub fn request_save<S: CtxScope>(
    buffer: &SharedBuffer,
    then: Option<AfterSave>,
    ctx: &mut CtxMut<'_, S>,
) {
    let languages = ctx.runtime().languages();
    queue_save(buffer, then, &ctx.config().editor, languages, ctx.dispatch().clone());
}

fn queue_save(
    buffer: &SharedBuffer,
    then: Option<AfterSave>,
    editor: &EditorConfig,
    languages: &LanguageRegistry,
    dispatch: DispatchBus,
) {
    let mut guard = buffer.write();
    if guard.source.path().is_none() {
        tracing::warn!("Skipping save for non-file buffer {}", guard.id);
        return;
    }
    if !guard.holds_whole_file() {
        let path = guard.source.path().map(Path::to_owned);
        drop(guard);
        return failed(&dispatch, path, SaveBufferError::PartialFile);
    }
    let Some(then) = format::join_pending(&mut guard, then.into_iter().collect()) else { return };
    let format = guard.format_config(editor);
    if format.on_save
        && let Some(formatter) = format::formatter_of(&guard)
    {
        let snapshot = Snapshot::take(&mut guard);
        let save = QueuedSave { snapshot, dispatch: dispatch.clone(), then };
        return format::start_save(buffer, &mut guard, formatter, format, save, editor, &dispatch);
    }
    save_now(buffer, &mut guard, &format, then, languages, dispatch);
}

/// Applies the cleanups `format` asks for and queues the text as it then stands.
pub(crate) fn save_now(
    buffer: &SharedBuffer,
    guard: &mut Buffer,
    format: &FormatConfig,
    then: Vec<AfterSave>,
    languages: &LanguageRegistry,
    dispatch: DispatchBus,
) {
    let line_ending = guard.line_ending;
    cleanup::clean_up(guard, format, line_ending, languages);
    let snapshot = Snapshot::take(guard);
    enqueue(buffer, guard, QueuedSave { snapshot, dispatch, then });
}

/// Queues `save` for a worker to write, in place of a queued save whose `then`s it runs after.
pub(crate) fn enqueue(buffer: &SharedBuffer, guard: &mut Buffer, save: QueuedSave) {
    // The worker already waiting for the lock writes the newer snapshot.
    if replace_queued(guard, save) {
        return;
    }
    let saving = guard.saving();
    let buffer = buffer.clone();
    tokio::task::spawn_blocking(move || {
        let _saving = saving.lock();
        write_queued(&buffer);
    });
}

/// Queues `save` in place of the queued one, taking over its `then`s; `true` if there was one.
fn replace_queued(guard: &mut Buffer, mut save: QueuedSave) -> bool {
    let superseded = guard.queued_save.take();
    let waiting = superseded.is_some();
    if let Some(superseded) = superseded {
        save.then.splice(0..0, superseded.then);
    }
    guard.queued_save = Some(Box::new(save));
    waiting
}

/// Queues the save waiting on `guard`'s formatter as it was asked for, unformatted.
pub(crate) fn queue_pending(guard: &mut Buffer) {
    if let Some(save) = format::take_pending_save(guard) {
        replace_queued(guard, save);
    }
}

/// Writes every buffer's pending and queued saves on this thread, for the server to stop without
/// losing them: a stopping runtime drops writes yet to start. The pending ones are unformatted.
/// Runs no `then`.
pub(crate) fn write_before_exit(buffers: &BufferStore) {
    for buffer in buffers.values() {
        {
            let mut guard = buffer.write();
            queue_pending(&mut guard);
            let Some(queued) = guard.queued_save.as_mut() else { continue };
            queued.then.clear();
        }
        let saving = buffer.read().saving();
        let _saving = saving.lock();
        write_queued(&buffer);
    }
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
fn write_queued(buffer: &SharedBuffer) {
    let (QueuedSave { snapshot, dispatch, then }, basis) = {
        let mut guard = buffer.write();
        let Some(queued) = guard.queued_save.take() else { return };
        // Take the file stamp after the preceding write, in the same borrow as the request.
        let basis = Basis::of(&guard)
            .filter(|_| guard.source_generation() == queued.snapshot.source_generation);
        (*queued, basis)
    };
    // The file this save was writing, which a later Save As may have moved the buffer away from.
    let target = basis.as_ref().map(|basis| basis.path.clone());
    let result =
        basis.context(SourceChangedSnafu).and_then(|basis| write_current(buffer, basis, snapshot));
    match result {
        Ok(saved) => {
            dispatch.dispatch_event::<BufferSaved>(saved);
            for then in then {
                then.send(&dispatch);
            }
        }
        Err(err) => failed(&dispatch, target, err),
    }
}

/// Reports `err` for the save of the buffer at `path`, if it still has one.
fn failed(dispatch: &DispatchBus, path: Option<PathBuf>, err: SaveBufferError) {
    let message = with_causes(&SaveFailed::new(err, path.as_deref()));
    tracing::error!("{message}");
    dispatch.dispatch_event::<UserNotification>(Notification::error(message));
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
        if let Err(error) = copy_contents(backup.as_file_mut(), &mut file) {
            backup.disable_cleanup(true);
            return RestoreBackupSnafu { path, backup: backup.path(), error }.fail();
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
    use crate::line_ending::LineEnding;
    use crate::notification::NotificationLevel;
    use crate::plugin::Plugin;
    use crate::syntax::LanguageRegistry;
    use crate::test::engine;
    use crate::test::engine::Recorder;
    use crate::test::engine::Stage;
    use crate::transaction::Transaction;

    const WINDOW: WindowId = WindowId::new(1);

    #[test]
    fn a_failed_write_names_the_file_once_then_why() {
        let path = PathBuf::from("/a");
        let source = io::Error::new(io::ErrorKind::PermissionDenied, "Permission denied");
        let failed = SaveFailed::new(SaveBufferError::WriteFile { path, source }, None);
        assert_eq!(with_causes(&failed), "Could not save \"/a\": Permission denied");
    }

    #[test]
    fn a_condition_is_told_after_the_file_it_was_found_on() {
        let failed = SaveFailed::new(SaveBufferError::PartialFile, Some(Path::new("/b")));
        assert_eq!(
            with_causes(&failed),
            "Could not save \"/b\": The buffer holds only part of the file"
        );
    }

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
        queue_save(buffer, then, &EditorConfig::default(), &languages, dispatch);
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
        queue_save(buffer, None, &editor, &LanguageRegistry::default(), dispatch);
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
        Some(AfterSave::new(WINDOW, ActionInvocation::of::<Then>(Step { n })))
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
    fn a_reload_drops_a_queued_save_and_its_continuation_and_says_so() {
        let (buffer, path, _dir) = load(b"a");
        let buffer = SharedBuffer::new(buffer);
        let events = Arc::new(Recorder::default());
        with_worker_held(|| {
            insert(&buffer, "b");
            save_with(&buffer, then(1), DispatchBus::new(events.clone()));
            fs::write(&path, b"external").unwrap();
            buffer.write().refresh_from_disk(&LanguageRegistry::default()).unwrap();
        });
        let notices = events.take_events::<UserNotification>();
        assert_eq!(notices.len(), 1);
        assert!(
            notices[0].message.ends_with("not saved. It was reloaded from disk"),
            "{}",
            notices[0].message
        );
        assert!(events.take_events::<BufferSaved>().is_empty());
        assert!(steps(&events).is_empty());
        assert_eq!(fs::read(path).unwrap(), b"external");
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
        buffer.undo(WINDOW, &LanguageRegistry::default()).expect("the cleanup undoes");
        assert_eq!(buffer.rope.to_string(), "a \t\r\nb\r\n  \r\nc  ");
        assert!(buffer.undo(WINDOW, &LanguageRegistry::default()).is_none(), "one step");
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
        let mut stage = Stage::new(engine::env(EditorConfig::default()), buffer, events.clone());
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
        let mut stage = Stage::new(engine::env(EditorConfig::default()), buffer, events.clone());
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
        assert!(error.message.contains("The buffer's original document has changed"));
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
        assert_eq!(
            error.message,
            format!(
                "Could not save {:?}: The file was modified by an external process",
                fs::canonicalize(&path).unwrap()
            )
        );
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
