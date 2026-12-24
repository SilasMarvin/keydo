use std::fs::Metadata;
use std::os::unix::fs::MetadataExt;
use std::path::Component;
use std::path::Path;
use std::path::PathBuf;

use encoding_rs::UTF_16BE;
use encoding_rs::UTF_16LE;
use snafu::OptionExt;
use snafu::ResultExt;

use super::AfterSave;
use super::AlreadyOpenSnafu;
use super::IrregularFileSnafu;
use super::ModifiedExternallySnafu;
use super::MultipleLinksSnafu;
use super::PartialFileSnafu;
use super::SaveBufferError;
use super::SourceChangedSnafu;
use super::WriteFileSnafu;
use super::cleanup;
use crate::buffer::BufferId;
use crate::buffer::core::language_config_at;
use crate::buffer::disk::Snapshot;
use crate::buffer::disk::destination;
use crate::buffer::events::Retarget;
use crate::buffer::events::SavedFile;
use crate::buffer::store::BufferHandle;
use crate::buffer::store::BufferReads;
use crate::context::CtxMut;
use crate::context::Global;
use crate::editorconfig::EditorConfigProperties;
use crate::transaction::Transaction;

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
                return MultipleLinksSnafu { path: resolved }.fail();
            }
            // Avoid asking to overwrite a file that is already open.
            check_available(buffers, &resolved)?;
        }
        Ok(Self { handle, source_generation, path, resolved, original })
    }

    pub fn needs_confirmation(&self) -> bool {
        self.original.is_some()
    }

    /// Save synchronously after any [required confirmation](Self::needs_confirmation), then run
    /// `then`. Writes the text cleaned up as the destination's `.editorconfig`, language and the
    /// editor ask for. Only after the write succeeds does it apply that cleanup as one undo
    /// step, change the buffer's path and announce [`BufferSaved`], after the cleanup's edit. On
    /// failure it returns the error, leaves the buffer as it was and drops `then`.
    ///
    /// [`BufferSaved`]: crate::buffer::events::BufferSaved
    pub fn save(
        self,
        then: Option<AfterSave>,
        ctx: &mut CtxMut<'_, Global>,
    ) -> Result<(), SaveBufferError> {
        let Self { handle, source_generation, path: requested, resolved, original } = self;
        // Another pane may have opened the destination while the prompt was waiting.
        check_available(ctx.buffers(), &resolved)?;
        let path = file_path(&requested)?;
        let config = EditorConfigProperties::find(&path);
        let languages = ctx.runtime().languages();
        let buffer = ctx.buffers().get_from_handle(&handle);
        let saving = buffer.read().saving();
        let writing = saving.lock();
        let (from, text, cleanup, epoch, encoding, has_bom) = {
            let mut guard = buffer.write();
            if guard.source_generation() != source_generation {
                return SourceChangedSnafu.fail();
            }
            // Written to the old file below, before the path changes.
            super::queue_pending(&mut guard);
            let language = language_config_at(languages, &guard.rope, &path);
            let format = cleanup::resolve(
                config.whitespace,
                language.as_deref(),
                &ctx.config().editor.format,
            );
            let line_ending = config.line_ending.unwrap_or(guard.line_ending);
            let cleanup = cleanup::changes(&guard.rope, &format, line_ending);
            let mut text = guard.rope.clone();
            if let Some(changes) = &cleanup {
                Transaction::from(changes.clone()).apply(&mut text);
            }
            let from = guard.source.path().map(Path::to_owned);
            let epoch = guard.history.mutation_epoch();
            (from, text, cleanup, epoch, guard.encoding, guard.has_bom)
        };
        super::write_queued(&buffer);
        // Match the decoder's precedence when the new file is opened again.
        let encoding = if has_bom { encoding } else { config.encoding.unwrap_or(encoding) };
        // Without a declared charset, UTF-16 needs a BOM to be recognized on reopen.
        let has_bom = has_bom
            || (config.encoding.is_none() && (encoding == UTF_16LE || encoding == UTF_16BE));
        let file = super::stage(&resolved, original.as_ref(), &text, encoding, has_bom)?;
        if resolve(&requested)? != resolved {
            return ModifiedExternallySnafu { path }.fail();
        }
        let stamp = super::publish(&resolved, original, file)?;
        let mut guard = buffer.write();
        if let Some(changes) = &cleanup {
            cleanup::commit(&mut guard, changes, epoch, languages);
        }
        let snapshot = Snapshot::take(&mut guard);
        guard.adopt_file(path.clone(), languages, &config);
        guard.encoding = encoding;
        guard.has_bom = has_bom;
        snapshot.mark_saved(&mut guard, stamp);
        let saved = SavedFile::of(&guard).context(SourceChangedSnafu)?;
        drop(guard);
        drop(writing);
        let store = &ctx.buffers().0;
        store.record_retarget(Retarget::new(handle.id(), from, path));
        store.record_saved(saved);
        if let Some(then) = then {
            then.send(ctx.dispatch());
        }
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

fn check_available(buffers: &BufferReads, path: &Path) -> Result<(), SaveBufferError> {
    if !buffers.holding_file(path).is_empty() {
        return AlreadyOpenSnafu { path }.fail();
    }
    Ok(())
}
