use std::path::PathBuf;

use encoding_rs as encoding;
use ropey::Rope;
use snafu::ResultExt;
use snafu::Snafu;

use crate::buffer::core::BufferSource;
use crate::buffer::disk::FileStamp;
use crate::buffer::events::BufferSaved;
use crate::buffer::shared::SharedBuffer;
use crate::dispatch::DispatchBus;
use crate::notification::Notification;
use crate::notification::UserNotification;

const BUF_SIZE: usize = 8192;

#[derive(Debug, Snafu)]
#[snafu(visibility(pub(crate)))]
#[non_exhaustive]
pub enum SaveBufferError {
    #[snafu(display("Parent directory does not exist for {path:?}"))]
    #[non_exhaustive]
    ParentDirMissing {
        #[snafu(implicit)]
        location: snafu::Location,
        path: PathBuf,
    },

    #[snafu(display("Failed to create parent directory for {path:?}"))]
    #[non_exhaustive]
    CreateParentDir {
        #[snafu(implicit)]
        location: snafu::Location,
        source: std::io::Error,
        path: PathBuf,
    },

    #[snafu(display("File modified by an external process: {path:?}"))]
    #[non_exhaustive]
    ModifiedExternally {
        #[snafu(implicit)]
        location: snafu::Location,
        path: PathBuf,
    },

    #[snafu(display("Path is read only: {path:?}"))]
    #[non_exhaustive]
    ReadOnly {
        #[snafu(implicit)]
        location: snafu::Location,
        path: PathBuf,
    },

    #[snafu(display("Failed to check read-only status for {path:?}"))]
    #[non_exhaustive]
    ReadOnlyCheck {
        #[snafu(implicit)]
        location: snafu::Location,
        source: keydo_stdx::faccess::FaccessError,
        path: PathBuf,
    },

    #[snafu(display("Failed to create backup for {path:?}"))]
    #[non_exhaustive]
    BackupCreate {
        #[snafu(implicit)]
        location: snafu::Location,
        source: std::io::Error,
        path: PathBuf,
    },

    #[snafu(display("Failed to persist backup for {path:?}"))]
    #[non_exhaustive]
    BackupPersist {
        #[snafu(implicit)]
        location: snafu::Location,
        source: tempfile::PathPersistError,
        path: PathBuf,
    },

    #[snafu(display("Failed to create backup file for {path:?}"))]
    #[non_exhaustive]
    BackupTempfile {
        #[snafu(implicit)]
        location: snafu::Location,
        source: std::io::Error,
        path: PathBuf,
    },

    #[snafu(display("Backup task failed for {path:?}"))]
    #[non_exhaustive]
    BackupTask {
        #[snafu(implicit)]
        location: snafu::Location,
        source: tokio::task::JoinError,
        path: PathBuf,
    },

    #[snafu(display("Failed to create file {path:?}"))]
    #[non_exhaustive]
    CreateFile {
        #[snafu(implicit)]
        location: snafu::Location,
        source: std::io::Error,
        path: PathBuf,
    },

    #[snafu(display("Failed to write file {path:?}"))]
    #[non_exhaustive]
    WriteFile {
        #[snafu(implicit)]
        location: snafu::Location,
        source: std::io::Error,
        path: PathBuf,
    },

    #[snafu(display("Failed to sync file {path:?}"))]
    #[non_exhaustive]
    SyncFile {
        #[snafu(implicit)]
        location: snafu::Location,
        source: std::io::Error,
        path: PathBuf,
    },

    #[snafu(display("Failed to restore backup for {path:?}"))]
    #[non_exhaustive]
    RestoreBackup {
        #[snafu(implicit)]
        location: snafu::Location,
        source: std::io::Error,
        path: PathBuf,
    },
}

pub fn save_buffer(buffer: SharedBuffer, dispatch: DispatchBus) {
    // The text is taken now, so an edit made after the save was asked for is not written.
    let (saving, ticket, buffer_id, path, text, revision, encoding, has_bom) = {
        let mut guard = buffer.write();
        let BufferSource::File { path, .. } = &guard.source else {
            tracing::warn!("Skipping save for non-file buffer {}", guard.id);
            return;
        };
        if !guard.holds_whole_file() {
            dispatch.dispatch_event::<UserNotification>(Notification::error(format!(
                "Save refused: {} holds only part of the file",
                path.display()
            )));
            return;
        }
        let path = path.clone();
        (
            guard.saving(),
            guard.take_save_ticket(),
            guard.id,
            path,
            guard.rope.clone(),
            guard.history.seal_current(),
            guard.encoding,
            guard.has_bom,
        )
    };
    tokio::spawn(async move {
        let mut newest_written = saving.lock().await;
        if *newest_written > ticket {
            return;
        }
        let saved_stamp = buffer.read().saved_stamp;
        match save_buffer_impl(path, text, saved_stamp, encoding, has_bom, false).await {
            Ok(stamp) => {
                *newest_written = ticket;
                let mut guard = buffer.write();
                guard.exists = true;
                guard.saved_stamp = stamp;
                guard.history.mark_saved(revision);
                dispatch.dispatch_event::<BufferSaved>(buffer_id);
            }
            Err(err) => {
                tracing::error!("Failed to save buffer {buffer_id}: {err:#}");
                dispatch.dispatch_event::<UserNotification>(Notification::error(format!(
                    "Save failed: {err}"
                )));
            }
        }
    });
}

async fn save_buffer_impl(
    path: PathBuf,
    text: Rope,
    saved_stamp: Option<FileStamp>,
    encoding: &'static encoding::Encoding,
    has_bom: bool,
    force: bool,
) -> Result<Option<FileStamp>, SaveBufferError> {
    let mut path = path;

    if let Ok(canon) = tokio::fs::canonicalize(&path).await {
        path = canon;
    }

    let write_path = tokio::fs::read_link(&path)
        .await
        .ok()
        .and_then(|p| {
            if p.is_relative() { path.parent().map(|parent| parent.join(p)) } else { Some(p) }
        })
        .unwrap_or_else(|| path.clone());

    if let Some(parent) = write_path.parent()
        && tokio::fs::metadata(parent).await.is_err()
    {
        if force {
            tokio::fs::create_dir_all(parent)
                .await
                .context(CreateParentDirSnafu { path: parent.to_path_buf() })?;
        } else {
            return ParentDirMissingSnafu { path: parent.to_path_buf() }.fail();
        }
    }

    if !force
        && let Ok(metadata) = tokio::fs::metadata(&write_path).await
        && saved_stamp.is_some_and(|saved| FileStamp::of(&metadata) != Some(saved))
    {
        return ModifiedExternallySnafu { path: write_path.clone() }.fail();
    }

    if keydo_stdx::faccess::readonly(&write_path)
        .await
        .context(ReadOnlyCheckSnafu { path: write_path.clone() })?
    {
        return ReadOnlySnafu { path: write_path.clone() }.fail();
    }

    let is_hardlink = keydo_stdx::faccess::hardlink_count(&write_path).await.unwrap_or(2) > 1;
    let backup: Option<PathBuf> = if tokio::fs::metadata(&write_path).await.is_ok() {
        let path_ = write_path.clone();
        let path_for_task = path_.clone();

        // tempfile + std::fs copy/rename are blocking; keep them off the async runtime.
        let backup = tokio::task::spawn_blocking(move || -> Result<PathBuf, SaveBufferError> {
            let mut builder = tempfile::Builder::new();
            let file_name = path_
                .file_name()
                .ok_or_else(|| {
                    std::io::Error::new(std::io::ErrorKind::InvalidInput, "missing file name")
                })
                .context(BackupTempfileSnafu { path: path_.clone() })?;
            builder.prefix(file_name);
            builder.suffix(".bck");

            let parent = path_
                .parent()
                .ok_or_else(|| {
                    std::io::Error::new(std::io::ErrorKind::InvalidInput, "missing parent")
                })
                .context(BackupTempfileSnafu { path: path_.clone() })?;

            let backup_path = if is_hardlink {
                builder
                    .make_in(parent, |backup| std::fs::copy(&path_, backup).map(|_| ()))
                    .context(BackupCreateSnafu { path: path_.clone() })?
                    .into_temp_path()
            } else {
                builder
                    .make_in(parent, |backup| std::fs::rename(&path_, backup))
                    .context(BackupCreateSnafu { path: path_.clone() })?
                    .into_temp_path()
            };

            backup_path.keep().context(BackupPersistSnafu { path: path_.clone() })
        })
        .await
        .context(BackupTaskSnafu { path: path_for_task })??;

        Some(backup)
    } else {
        None
    };

    let write_result: Result<_, SaveBufferError> = async {
        let mut dst = tokio::fs::File::create(&write_path)
            .await
            .context(CreateFileSnafu { path: write_path.clone() })?;
        to_writer(&mut dst, encoding, has_bom, &text)
            .await
            .context(WriteFileSnafu { path: write_path.clone() })?;
        dst.sync_all().await.context(SyncFileSnafu { path: write_path.clone() })?;
        Ok(())
    }
    .await;

    if let Some(backup) = backup {
        if is_hardlink {
            if write_result.is_err() {
                tokio::fs::copy(&backup, &write_path)
                    .await
                    .context(RestoreBackupSnafu { path: write_path.clone() })?;
            }

            let _ = tokio::fs::remove_file(backup).await;
        } else if write_result.is_err() {
            tokio::fs::rename(&backup, &write_path)
                .await
                .context(RestoreBackupSnafu { path: write_path.clone() })?;
        } else {
            let write_path = write_path.clone();
            let _ = tokio::task::spawn_blocking(move || {
                if let Err(err) = keydo_stdx::faccess::copy_metadata(&backup, &write_path) {
                    tracing::error!(
                        "Failed to copy metadata from {backup:?} to {write_path:?}: {err:#}"
                    );
                }
                let _ = std::fs::remove_file(backup);
            })
            .await;
        }
    }

    write_result?;

    Ok(tokio::fs::metadata(&write_path).await.ok().as_ref().and_then(FileStamp::of))
}

fn apply_bom(encoding: &'static encoding::Encoding, out: &mut [u8]) -> usize {
    if encoding == encoding::UTF_8 {
        out[..3].copy_from_slice(&[0xEF, 0xBB, 0xBF]);
        3
    } else if encoding == encoding::UTF_16LE {
        out[..2].copy_from_slice(&[0xFF, 0xFE]);
        2
    } else if encoding == encoding::UTF_16BE {
        out[..2].copy_from_slice(&[0xFE, 0xFF]);
        2
    } else {
        0
    }
}

/// Encodes the text inside `rope` into the given `encoding` and writes the
/// encoded output into `writer.` As a `Rope` can only contain valid UTF-8,
/// replacement characters may appear in the encoded text.
async fn to_writer<W: tokio::io::AsyncWriteExt + Unpin + ?Sized>(
    writer: &mut W,
    encoding: &'static encoding::Encoding,
    has_bom: bool,
    rope: &Rope,
) -> Result<(), std::io::Error> {
    let iter = rope.chunks().filter(|chunk| !chunk.is_empty()).chain(std::iter::once(""));
    let mut buf = [0u8; BUF_SIZE];
    let mut total_written = if has_bom { apply_bom(encoding, &mut buf) } else { 0 };
    let mut encoder = encoding.new_encoder();

    for chunk in iter {
        let is_empty = chunk.is_empty();
        let mut total_read = 0usize;

        loop {
            let (result, read, written, ..) =
                encoder.encode_from_utf8(&chunk[total_read..], &mut buf[total_written..], is_empty);
            total_read += read;
            total_written += written;
            match result {
                encoding::CoderResult::InputEmpty => break,
                encoding::CoderResult::OutputFull => {
                    writer.write_all(&buf[..total_written]).await?;
                    total_written = 0;
                }
            }
        }

        if is_empty {
            writer.write_all(&buf[..total_written]).await?;
            writer.flush().await?;
            break;
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use std::io::Write as _;
    use std::sync::Arc;

    use super::*;
    use crate::buffer::core::Buffer;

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
    fn loading_preserves_bytes_exactly() {
        let (buffer, _path, _dir) = load(EXOTIC);
        assert_eq!(
            buffer.rope.to_string().as_bytes(),
            EXOTIC,
            "rope contents must equal the file byte-for-byte"
        );
    }

    #[test]
    fn a_save_leaves_the_buffer_unmodified() {
        let rt =
            tokio::runtime::Builder::new_current_thread().enable_all().build().expect("runtime");
        let (mut buffer, _path, _dir) = load(b"a\n");
        let changes = crate::transaction::Transaction::change(
            &buffer.rope,
            [(0, 0, Some("b".into()))].into_iter(),
        );
        let base = buffer.history.mutation_epoch();
        buffer
            .apply(changes.changes(), base, &crate::syntax::LanguageRegistry::default())
            .expect("edit");
        assert!(buffer.is_modified());
        let buffer = SharedBuffer::new(buffer);
        let dispatch = DispatchBus::new(Arc::new(crate::test::runtime::NoopDispatchSink));

        let saved = rt.block_on(async {
            save_buffer(buffer.clone(), dispatch);
            let settled = async {
                while buffer.read().is_modified() {
                    tokio::task::yield_now().await;
                }
            };
            tokio::time::timeout(std::time::Duration::from_secs(5), settled).await
        });

        assert!(saved.is_ok(), "the save finished and cleared the flag");
    }

    #[test]
    fn a_save_writes_the_text_as_it_was_when_asked_for() {
        let rt =
            tokio::runtime::Builder::new_current_thread().enable_all().build().expect("runtime");
        let (buffer, path, _dir) = load(b"a\n");
        let buffer = SharedBuffer::new(buffer);
        let dispatch = DispatchBus::new(Arc::new(crate::test::runtime::NoopDispatchSink));
        let edit = |buffer: &SharedBuffer, text: &str| {
            let mut buffer = buffer.write();
            let txn = crate::transaction::Transaction::change(
                &buffer.rope,
                [(0, 0, Some(text.into()))].into_iter(),
            );
            let base = buffer.history.mutation_epoch();
            buffer
                .apply(txn.changes(), base, &crate::syntax::LanguageRegistry::default())
                .expect("edit");
        };

        rt.block_on(async {
            edit(&buffer, "b");
            let before = buffer.read().saved_stamp;
            save_buffer(buffer.clone(), dispatch);
            edit(&buffer, "c");
            let written = async {
                while buffer.read().saved_stamp == before {
                    tokio::task::yield_now().await;
                }
            };
            tokio::time::timeout(std::time::Duration::from_secs(5), written).await.expect("saved");
        });

        assert_eq!(std::fs::read(&path).expect("read"), b"ba\n");
        assert!(buffer.read().is_modified(), "the later edit is still unsaved");
    }

    #[test]
    fn a_save_of_part_of_a_file_leaves_the_file_alone() {
        let rt =
            tokio::runtime::Builder::new_current_thread().enable_all().build().expect("runtime");
        let (_, path, _dir) = load(b"a\nb\nc\n");
        let mut buffer =
            Buffer::builder().from_file(path.clone()).with_line_range(0..1).build().expect("load");
        let txn = crate::transaction::Transaction::change(
            &buffer.rope,
            [(0, 0, Some("x".into()))].into_iter(),
        );
        let base = buffer.history.mutation_epoch();
        buffer
            .apply(txn.changes(), base, &crate::syntax::LanguageRegistry::default())
            .expect("edit");
        let buffer = SharedBuffer::new(buffer);
        let dispatch = DispatchBus::new(Arc::new(crate::test::runtime::NoopDispatchSink));

        rt.block_on(async {
            save_buffer(buffer.clone(), dispatch);
            for _ in 0..100 {
                tokio::task::yield_now().await;
            }
        });

        assert_eq!(std::fs::read(&path).expect("read"), b"a\nb\nc\n");
        assert!(buffer.read().is_modified());
    }

    #[test]
    fn a_save_over_a_rewrite_in_the_same_clock_tick_is_refused() {
        let rt =
            tokio::runtime::Builder::new_current_thread().enable_all().build().expect("runtime");
        let (buffer, path, _dir) = load(b"a\n");
        let loaded = std::fs::metadata(&path).and_then(|meta| meta.modified()).expect("mtime");
        std::fs::write(&path, b"longer\n").expect("rewrite");
        let file = std::fs::File::options().write(true).open(&path).expect("open");
        file.set_modified(loaded).expect("same tick");

        let saved = rt.block_on(save_buffer_impl(
            path.clone(),
            Rope::from_str("b\n"),
            buffer.saved_stamp,
            buffer.encoding,
            buffer.has_bom,
            false,
        ));

        assert!(matches!(saved, Err(SaveBufferError::ModifiedExternally { .. })), "{saved:?}");
        assert_eq!(std::fs::read(&path).expect("read"), b"longer\n", "the rewrite survives");
    }

    #[test]
    fn a_save_waits_for_the_one_before_it() {
        let rt =
            tokio::runtime::Builder::new_current_thread().enable_all().build().expect("runtime");
        let (mut buffer, path, _dir) = load(b"a\n");
        let txn = crate::transaction::Transaction::change(
            &buffer.rope,
            [(0, 0, Some("b".into()))].into_iter(),
        );
        let base = buffer.history.mutation_epoch();
        buffer
            .apply(txn.changes(), base, &crate::syntax::LanguageRegistry::default())
            .expect("edit");
        let saving = buffer.saving();
        let buffer = SharedBuffer::new(buffer);
        let dispatch = DispatchBus::new(Arc::new(crate::test::runtime::NoopDispatchSink));

        rt.block_on(async {
            let earlier = saving.lock().await;
            save_buffer(buffer.clone(), dispatch);
            for _ in 0..100 {
                tokio::task::yield_now().await;
            }
            assert_eq!(std::fs::read(&path).expect("read"), b"a\n", "nothing written yet");
            drop(earlier);
            let settled = async {
                while buffer.read().is_modified() {
                    tokio::task::yield_now().await;
                }
            };
            tokio::time::timeout(std::time::Duration::from_secs(5), settled).await.expect("saved");
        });

        assert_eq!(std::fs::read(&path).expect("read"), b"ba\n");
    }

    #[test]
    fn save_round_trips_every_line_break_byte_for_byte() {
        let rt =
            tokio::runtime::Builder::new_current_thread().enable_all().build().expect("runtime");
        let (buffer, path, _dir) = load(EXOTIC);
        let encoding = buffer.encoding;
        let has_bom = buffer.has_bom;
        let rope = buffer.rope.clone();

        rt.block_on(async {
            save_buffer_impl(path.clone(), rope, None, encoding, has_bom, false)
                .await
                .expect("save");
        });

        let after = std::fs::read(&path).expect("read back");
        assert_eq!(
            after,
            EXOTIC,
            "saved bytes must be identical to the loaded bytes\n  before: {:?}\n  after:  {:?}",
            String::from_utf8_lossy(EXOTIC),
            String::from_utf8_lossy(&after)
        );
    }

    /// What the rest of the editor believes about this text, recorded so the ropey feature
    /// change shows up here as a diff rather than as a surprise somewhere else.
    #[test]
    fn records_what_the_rope_thinks_the_lines_are() {
        let (buffer, _path, _dir) = load(EXOTIC);
        let lines: Vec<String> = buffer.rope.lines().map(|l| l.to_string()).collect();
        eprintln!("len_lines = {}", buffer.rope.len_lines());
        eprintln!("lines = {lines:?}");
        eprintln!("detected line_ending = {:?}", buffer.line_ending);
        // Recorded for the report; both feature states are printed, neither is asserted here.
    }
}
