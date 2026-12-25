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
mod tests;
