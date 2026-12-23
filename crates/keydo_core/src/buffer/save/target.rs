use std::fs::Metadata;
use std::os::unix::fs::MetadataExt;
use std::path::Component;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;

use encoding_rs::UTF_16BE;
use encoding_rs::UTF_16LE;
use ropey::Rope;
use snafu::OptionExt;
use snafu::ResultExt;

use super::AfterSave;
use super::AfterWrite;
use super::AlreadyOpenSnafu;
use super::IrregularFileSnafu;
use super::ModifiedExternallySnafu;
use super::MultipleLinksSnafu;
use super::PartialFileSnafu;
use super::SaveBufferError;
use super::SourceChangedSnafu;
use super::WriteFileSnafu;
use super::cleanup;
use super::pending;
use super::pending::SaveJob;
use crate::buffer::BufferId;
use crate::buffer::core::language_config_at;
use crate::buffer::disk::Snapshot;
use crate::buffer::disk::destination;
use crate::buffer::events::Retarget;
use crate::buffer::events::SavedFile;
use crate::buffer::store::BufferHandle;
use crate::buffer::store::BufferReads;
use crate::buffer::store::BufferStore;
use crate::context::CtxMut;
use crate::context::Global;
use crate::editorconfig::EditorConfigProperties;
use crate::formatting::Purpose;
use crate::formatting::jobs;
use crate::formatting::jobs::FormatJob;
use crate::syntax::LanguageRegistry;
use crate::transaction::ChangeSet;

/// A proposed new path for one buffer. Keep this through overwrite confirmation so the
/// approval applies only to the file the user saw.
pub struct SaveTarget {
    handle: BufferHandle,
    source_generation: u64,
    path: PathBuf,
    resolved: PathBuf,
    original: Option<Metadata>,
}

impl SaveTarget {
    /// Checks a new absolute path. Use [`super::request_save`] for the current one.
    pub fn prepare(
        buffers: &BufferReads,
        id: BufferId,
        path: PathBuf,
    ) -> Result<Self, SaveBufferError> {
        let handle = buffers.lease(id).context(SourceChangedSnafu)?;
        let buffer = buffers.get_from_handle(&handle);
        let source_generation = {
            let buffer = buffer.read();
            if buffer.source.path().is_some() && !buffer.holds_whole_file() {
                return PartialFileSnafu.fail();
            }
            buffer.source_generation()
        };
        let resolved = resolve(&path)?;
        let original = super::inspect(&resolved)?;
        if let Some(meta) = &original {
            if meta.nlink() > 1 {
                return MultipleLinksSnafu { path }.fail();
            }
            // Avoid asking to overwrite a file that is already open.
            check_available(&buffers.0, &resolved, id)?;
        }
        Ok(Self { handle, source_generation, path, resolved, original })
    }

    pub fn needs_confirmation(&self) -> bool {
        self.original.is_some()
    }

    /// Saves after any [required confirmation](Self::needs_confirmation), then runs `then`.
    ///
    /// The text is cleaned up as the destination's `.editorconfig`, language and the editor ask
    /// for. Without a formatter to run, the write is synchronous: only after it succeeds does
    /// this apply that cleanup as one undo step, change the buffer's path and announce
    /// [`BufferSaved`], after the cleanup's edit. On failure it returns the error, leaves the
    /// buffer as it was and drops `then`.
    ///
    /// With format-on-save on and a formatter for the destination's language, this returns once
    /// the request is made, and the write follows the formatter's answer as
    /// [`request_save`](super::request_save) describes. The path still changes only once the
    /// file is written; a failure is reported in a [`UserNotification`].
    ///
    /// [`BufferSaved`]: crate::buffer::events::BufferSaved
    /// [`UserNotification`]: crate::notification::UserNotification
    pub fn save(
        mut self,
        then: Option<AfterSave>,
        ctx: &mut CtxMut<'_, Global>,
    ) -> Result<(), SaveBufferError> {
        let store = Arc::clone(&ctx.buffers().0);
        // Another pane may have opened the destination while the prompt was waiting.
        check_available(&store, &self.resolved, self.handle.id())?;
        let path = file_path(&self.path)?;
        let config = EditorConfigProperties::find(&path);
        let buffer = store.get_from_handle(&self.handle);
        if buffer.read().source_generation() != self.source_generation {
            return SourceChangedSnafu.fail();
        }
        // What is queued or formatting for the original path is written there first. An earlier
        // Save As written now moves the buffer, but this one still follows it.
        pending::flush_pending(&buffer, ctx);
        super::write_now(&buffer);
        self.source_generation = buffer.read().source_generation();
        let editor = &ctx.config().editor;
        let languages = ctx.runtime().languages();
        let mut guard = buffer.write();
        let language = language_config_at(languages, &guard.rope, &path);
        let format = cleanup::resolve(config.whitespace, language.as_deref(), &editor.format);
        let line_ending = config.line_ending.unwrap_or(guard.line_ending);
        let formatters = format.on_save.then(|| ctx.runtime().formatters().of(language.as_deref()));
        let destination = Destination { target: self, path, config };
        let (Some(language), Some(formatters)) =
            (language, formatters.filter(|formatters| !formatters.is_empty()))
        else {
            let (text, changes) = pending::cleaned(&guard.rope, None, &format, line_ending);
            let epoch = guard.history.mutation_epoch();
            drop(guard);
            destination.write(&text, Finish::Apply { changes, epoch }, &store, languages)?;
            if let Some(then) = then {
                then.send(ctx.dispatch());
            }
            return Ok(());
        };
        let root = ctx.root_of(Some(&destination.path));
        let path = Some(destination.path.clone());
        let request = jobs::request_for(&guard, path, language, line_ending, editor, root);
        let save = SaveJob {
            snapshot: Snapshot::take(&mut guard),
            format: format.clone(),
            line_ending,
            after: AfterWrite::alone(then),
            destination: Some(destination),
            dispatch: ctx.dispatch().clone(),
        };
        let purpose = Purpose::Save(Box::new(save));
        let job = FormatJob::new(&guard, request, &formatters, format.timeout, purpose);
        jobs::start(&buffer, guard, job, &store.formatting);
        Ok(())
    }
}

/// The new path of a Save As, confirmed, and what its `.editorconfig` says.
pub(crate) struct Destination {
    target: SaveTarget,
    /// The path to take, resolved through its directory.
    path: PathBuf,
    config: EditorConfigProperties,
}

/// What a write to a new path makes of the buffer once it succeeds.
pub(crate) enum Finish {
    /// Applies `changes`, measured at `epoch`, as one undo step, then saves the text.
    Apply { changes: Option<ChangeSet>, epoch: u64 },
    /// Marks the revision this snapshot took as saved.
    Saved(Snapshot),
}

impl Destination {
    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    /// Drops this Save As unwritten, its hold on the buffer released once no buffer is locked.
    pub(crate) fn release_later(self) {
        self.target.handle.release_later();
    }

    /// Writes `text` to the new path, then makes the buffer what `finish` says and moves it
    /// there. Leaves the buffer as it was on failure.
    pub(crate) fn write(
        self,
        text: &Rope,
        finish: Finish,
        store: &BufferStore,
        languages: &LanguageRegistry,
    ) -> Result<(), SaveBufferError> {
        let Self { target, path, config } = self;
        let SaveTarget { handle, source_generation, path: requested, resolved, original } = target;
        let buffer = store.get_from_handle(&handle);
        let saving = buffer.read().saving();
        let writing = saving.lock();
        // Another pane may have opened the destination since the Save As was confirmed.
        check_available(store, &resolved, handle.id())?;
        let (from, encoding, has_bom) = {
            let guard = buffer.read();
            if guard.source_generation() != source_generation {
                return SourceChangedSnafu.fail();
            }
            let from = guard.source.path().map(Path::to_owned);
            (from, guard.encoding, guard.has_bom)
        };
        // Match the decoder's precedence when the new file is opened again.
        let encoding = if has_bom { encoding } else { config.encoding.unwrap_or(encoding) };
        // Without a declared charset, UTF-16 needs a BOM to be recognized on reopen.
        let has_bom = has_bom
            || (config.encoding.is_none() && (encoding == UTF_16LE || encoding == UTF_16BE));
        let file = super::stage(&resolved, original.as_ref(), text, encoding, has_bom)?;
        if resolve(&requested)? != resolved {
            return ModifiedExternallySnafu { path }.fail();
        }
        let stamp = super::publish(&resolved, original, file)?;
        let mut guard = buffer.write();
        let snapshot = match finish {
            Finish::Apply { changes, epoch } => {
                if let Some(changes) = &changes {
                    cleanup::commit(&mut guard, changes, epoch, languages);
                }
                Snapshot::take(&mut guard)
            }
            Finish::Saved(snapshot) => snapshot,
        };
        guard.adopt_file(path.clone(), languages, &config);
        guard.encoding = encoding;
        guard.has_bom = has_bom;
        snapshot.mark_saved(&mut guard, stamp);
        let saved = SavedFile::of(&guard).context(SourceChangedSnafu)?;
        drop(guard);
        drop(writing);
        store.record_retarget(Retarget::new(handle.id(), from, path));
        store.record_saved(saved);
        Ok(())
    }
}

// An ancestor walk over `src/../file` would read src's .editorconfig. Resolve the directory
// through the filesystem, preserving the final name even when it is a symlink.
fn file_path(path: &Path) -> Result<PathBuf, SaveBufferError> {
    if !path.components().any(|part| part == Component::ParentDir) {
        return Ok(path.to_owned());
    }
    let parent = path.parent().context(IrregularFileSnafu { path })?;
    let name = path.file_name().context(IrregularFileSnafu { path })?;
    Ok(parent.canonicalize().context(WriteFileSnafu { path })?.join(name))
}

fn resolve(path: &Path) -> Result<PathBuf, SaveBufferError> {
    if !path.is_absolute() {
        return IrregularFileSnafu { path }.fail();
    }
    destination(path).context(WriteFileSnafu { path })
}

/// Fails if a buffer other than `own` holds `path`.
fn check_available(
    buffers: &BufferStore,
    path: &Path,
    own: BufferId,
) -> Result<(), SaveBufferError> {
    if buffers.holding_file(path).iter().any(|&holder| holder != own) {
        return AlreadyOpenSnafu { path }.fail();
    }
    Ok(())
}
