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
use crate::buffer::events::BufferSaved;
use crate::buffer::events::Retarget;
use crate::buffer::events::SavedFile;
use crate::buffer::store::BufferHandle;
use crate::buffer::store::BufferReads;
use crate::context::CtxMut;
use crate::context::Global;
use crate::editorconfig::EditorConfigProperties;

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
            check_available(buffers, &resolved)?;
        }
        Ok(Self { handle, source_generation, path, resolved, original })
    }

    pub fn needs_confirmation(&self) -> bool {
        self.original.is_some()
    }

    /// Save synchronously after any [required confirmation](Self::needs_confirmation), then run
    /// `then`. First applies the whitespace cleanups the destination's `.editorconfig`, language
    /// and the editor ask for, as one undo step. Changes the buffer's path and dispatches
    /// [`BufferSaved`] only after the write succeeds; on failure returns the error and drops
    /// `then`.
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
        let buffer = ctx.buffers().get_from_handle(&handle);
        let saving = buffer.read().saving();
        let writing = saving.lock();
        let (from, snapshot) = {
            let mut guard = buffer.write();
            if guard.source_generation() != source_generation {
                return SourceChangedSnafu.fail();
            }
            let languages = ctx.runtime().languages();
            let language = language_config_at(languages, &guard.rope, &path);
            let format = cleanup::resolve(
                config.whitespace,
                language.as_deref(),
                &ctx.config().editor.format,
            );
            let line_ending = config.line_ending.unwrap_or(guard.line_ending);
            cleanup::clean_up(&mut guard, &format, line_ending, languages);
            (guard.source.path().map(Path::to_owned), Snapshot::take(&mut guard))
        };
        super::write_queued(&buffer);
        // Match the decoder's precedence when the new file is opened again.
        let encoding = if snapshot.has_bom {
            snapshot.encoding
        } else {
            config.encoding.unwrap_or(snapshot.encoding)
        };
        // Without a declared charset, UTF-16 needs a BOM to be recognized on reopen.
        let has_bom = snapshot.has_bom
            || (config.encoding.is_none() && (encoding == UTF_16LE || encoding == UTF_16BE));
        let file = super::stage(&resolved, original.as_ref(), &snapshot.text, encoding, has_bom)?;
        if resolve(&requested)? != resolved {
            return ModifiedExternallySnafu { path }.fail();
        }
        let stamp = super::publish(&resolved, original, file)?;
        let mut guard = buffer.write();
        guard.adopt_file(path.clone(), ctx.runtime().languages(), &config);
        guard.encoding = encoding;
        guard.has_bom = has_bom;
        snapshot.mark_saved(&mut guard, stamp);
        let saved = SavedFile::of(&guard).context(SourceChangedSnafu)?;
        drop(guard);
        drop(writing);
        ctx.buffers().0.record_retarget(Retarget::new(handle.id(), from, path));
        ctx.dispatch().dispatch_event::<BufferSaved>(saved);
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
