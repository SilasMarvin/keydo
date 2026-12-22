//! A buffer's file as it is on disk, and what changed there since the buffer last read it.

use std::fs;
use std::io;
use std::io::Seek;
use std::path::Path;
use std::path::PathBuf;
use std::time::SystemTime;

use encoding_rs as encoding;
use ropey::Rope;
use snafu::ResultExt;
use snafu::Snafu;
use snafu::ensure;

use super::core::Buffer;
use super::core::BufferSource;
use super::core::EncodingInfo;
use super::core::from_reader;
use crate::buffer::save::AfterSave;
use crate::buffer::shared::SharedBuffer;
use crate::diff;
use crate::dispatch::DispatchBus;
use crate::editorconfig::EditorConfigProperties;
use crate::history::RevisionId;
use crate::transaction::ChangeSet;

#[derive(Debug, Snafu)]
#[non_exhaustive]
pub enum FileReadError {
    #[snafu(display("Error reading file: {path:?} - {source:?}"))]
    #[non_exhaustive]
    Reading {
        #[snafu(implicit)]
        location: snafu::Location,
        source: io::Error,
        path: PathBuf,
    },

    #[snafu(display("Refusing to read binary file: {path:?}"))]
    #[non_exhaustive]
    Binary {
        #[snafu(implicit)]
        location: snafu::Location,
        path: PathBuf,
    },
}

/// The file a write would reach, including a dangling symlink's target and a new file's parent.
pub(crate) fn destination(path: &Path) -> io::Result<PathBuf> {
    let missing = match path.canonicalize() {
        Err(err) if err.kind() == io::ErrorKind::NotFound => err,
        other => return other,
    };
    let mut target = path.to_owned();
    // A link can change after canonicalize checked for cycles.
    let mut remaining = 40;
    loop {
        match target.read_link() {
            Ok(link) => {
                if remaining == 0 {
                    return Err(io::Error::from_raw_os_error(libc::ELOOP));
                }
                remaining -= 1;
                target.pop();
                target.push(link);
            }
            Err(err) if err.kind() == io::ErrorKind::NotFound => break,
            Err(err) => return Err(err),
        }
    }
    let Some(name) = target.file_name() else { return Err(missing) };
    // A trailing slash or "/." requires an existing directory.
    if !target.as_os_str().as_encoded_bytes().ends_with(name.as_encoded_bytes()) {
        return Err(missing);
    }
    let parent = target.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    Ok(parent.canonicalize()?.join(name))
}

/// When a file was last written and how long it was, to tell whether it has changed since.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileStamp {
    pub modified: SystemTime,
    pub len: u64,
}

impl FileStamp {
    pub fn of(metadata: &fs::Metadata) -> Option<Self> {
        Some(Self { modified: metadata.modified().ok()?, len: metadata.len() })
    }
}

/// The most recent save request that has yet to start writing.
pub(crate) struct QueuedSave {
    pub(crate) snapshot: Snapshot,
    pub(crate) dispatch: DispatchBus,
    /// Run in order once the snapshot is written.
    pub(crate) then: Vec<AfterSave>,
}

pub(crate) struct Snapshot {
    pub(crate) text: Rope,
    pub(crate) encoding: &'static encoding::Encoding,
    pub(crate) has_bom: bool,
    pub(crate) source_generation: u64,
    revision: RevisionId,
}

impl Snapshot {
    pub(crate) fn take(buffer: &mut Buffer) -> Self {
        Self {
            text: buffer.rope.clone(),
            encoding: buffer.encoding,
            has_bom: buffer.has_bom,
            source_generation: buffer.source_generation(),
            revision: buffer.history.seal_current(),
        }
    }

    pub(crate) fn mark_saved(self, buffer: &mut Buffer, stamp: Option<FileStamp>) {
        buffer.exists = true;
        buffer.saved_stamp = stamp;
        buffer.history.mark_saved(self.revision);
    }
}

/// A file's text as it is on disk.
#[derive(Debug)]
pub struct OnDisk {
    pub exists: bool,
    pub rope: Rope,
    pub(crate) encoding: &'static encoding::Encoding,
    pub has_bom: bool,
    pub stamp: Option<FileStamp>,
    /// What the `.editorconfig` files over the file said when it was read.
    pub(crate) editorconfig: EditorConfigProperties,
}

impl OnDisk {
    /// Reads the whole file at `path`. A missing file reads as empty.
    pub fn read(path: &Path) -> Result<Self, FileReadError> {
        Self::read_with(path, from_reader)
    }

    /// Reads the file at `path` through `read`, which is given the encoding `.editorconfig` names,
    /// and again without one when the file is not in that encoding. A missing file reads as empty.
    pub(crate) fn read_with(
        path: &Path,
        mut read: impl FnMut(
            &mut fs::File,
            Option<&'static encoding::Encoding>,
        ) -> io::Result<(Rope, EncodingInfo, bool)>,
    ) -> Result<Self, FileReadError> {
        let editorconfig = EditorConfigProperties::find(path);
        let mut file = match fs::File::open(path) {
            Ok(file) => file,
            Err(err) if err.kind() == io::ErrorKind::NotFound => {
                return Ok(Self {
                    exists: false,
                    rope: Rope::new(),
                    encoding: editorconfig.encoding.unwrap_or(encoding::UTF_8),
                    has_bom: false,
                    stamp: None,
                    editorconfig,
                });
            }
            Err(err) => return Err(err).context(ReadingSnafu { path }),
        };
        // Stamped before reading, so a write that lands during the read is seen as a change.
        let stamp = file.metadata().ok().as_ref().and_then(FileStamp::of);
        let read = match read(&mut file, editorconfig.encoding) {
            Err(err)
                if err.kind() == io::ErrorKind::InvalidData && editorconfig.encoding.is_some() =>
            {
                file.seek(io::SeekFrom::Start(0)).and_then(|_| read(&mut file, None))
            }
            read => read,
        };
        let (rope, info, binary) = read.context(ReadingSnafu { path })?;
        ensure!(!binary, BinarySnafu { path });
        Ok(Self {
            exists: true,
            rope,
            encoding: info.encoding,
            has_bom: info.has_bom,
            stamp,
            editorconfig,
        })
    }
}

/// A file read and diffed against a buffer's text at `base_epoch`, for [`Buffer::reload`].
#[derive(Debug)]
#[non_exhaustive]
pub struct Reload {
    pub on_disk: OnDisk,
    pub changes: ChangeSet,
    pub base_epoch: u64,
}

impl Reload {
    pub fn diffed(rope: &Rope, base_epoch: u64, on_disk: OnDisk) -> Self {
        Self { changes: diff::changes(rope, &on_disk.rope), base_epoch, on_disk }
    }
}

/// What a buffer's file did on disk since the buffer last loaded or saved it.
#[derive(Debug)]
pub enum DiskChange {
    /// It changed and the buffer has no unsaved changes, so it can be reloaded.
    Changed(Reload),
    /// It changed under unsaved changes.
    Conflicted { stamp: FileStamp },
    /// It was deleted.
    Missing,
}

/// What a look at a buffer's file went on: the buffer's file as the buffer last knew it.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Basis {
    pub path: PathBuf,
    pub saved: Option<FileStamp>,
    pub existed: bool,
}

impl Basis {
    pub fn of(buffer: &Buffer) -> Option<Self> {
        let BufferSource::File { path, .. } = &buffer.source else { return None };
        Some(Self { path: path.clone(), saved: buffer.saved_stamp, existed: buffer.exists })
    }
}

/// What a look at a buffer's file found, and what it went on; stale once that changes.
#[derive(Debug)]
#[non_exhaustive]
pub struct DiskCheck {
    pub basis: Basis,
    pub change: DiskChange,
}

impl DiskCheck {
    #[doc(hidden)]
    pub fn new(basis: Basis, change: DiskChange) -> Self {
        Self { basis, change }
    }
}

/// What changed in a buffer's file since it was loaded or saved, read without its lock.
///
/// Blocks while the buffer saves, so must not be called from async code.
pub fn check_disk(buffer: &SharedBuffer) -> Result<Option<DiskCheck>, FileReadError> {
    let saving = buffer.read().saving();
    let _saving = saving.lock();
    let Some(basis) = Basis::of(&buffer.read()) else { return Ok(None) };
    let gone = |basis: Basis| {
        let change = basis.existed.then_some(DiskChange::Missing);
        Ok(change.map(|change| DiskCheck { basis, change }))
    };
    let stamp = match fs::metadata(&basis.path) {
        Ok(metadata) => FileStamp::of(&metadata),
        Err(err) if err.kind() == io::ErrorKind::NotFound => return gone(basis),
        Err(err) => return Err(err).context(ReadingSnafu { path: basis.path }),
    };
    // A file back where one was deleted is read again, whatever its stamp.
    let changed = |stamp: &FileStamp| !basis.existed || basis.saved != Some(*stamp);
    let Some(stamp) = stamp.filter(changed) else { return Ok(None) };
    if buffer.read().is_modified() {
        return Ok(Some(DiskCheck { basis, change: DiskChange::Conflicted { stamp } }));
    }
    let on_disk = OnDisk::read(&basis.path)?;
    if !on_disk.exists {
        // Deleted between the look and the read.
        return gone(basis);
    }
    let (rope, epoch) = {
        let guard = buffer.read();
        (guard.rope.clone(), guard.history.mutation_epoch())
    };
    let change = DiskChange::Changed(Reload::diffed(&rope, epoch, on_disk));
    Ok(Some(DiskCheck { basis, change }))
}

#[cfg(test)]
mod tests;
