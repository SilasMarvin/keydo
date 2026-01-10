use std::path::PathBuf;
use std::sync::Arc;
use std::time::SystemTime;

use parking_lot::RwLock;
use ropey::Rope;
use snafu::ResultExt;
use snafu::Snafu;
use snafu::location;
use tokio::io::AsyncWriteExt;
use url::Url;

use crate::buffer::Buffer;
use crate::buffer::SavedBuffer;
use crate::dispatch::DispatchBus;

#[derive(Debug, Snafu)]
#[snafu(visibility(pub))]
pub enum SaveBufferError {
    #[snafu(display("Only file:// URLs are supported for saving: {url}"))]
    InvalidUrl {
        #[snafu(implicit)]
        location: snafu::Location,
        url: Url,
    },

    #[snafu(display("Failed to create parent directory for {path:?}"))]
    CreateParentDir {
        #[snafu(implicit)]
        location: snafu::Location,
        source: std::io::Error,
        path: PathBuf,
    },

    #[snafu(display("File modified by an external process: {path:?}"))]
    ModifiedExternally {
        #[snafu(implicit)]
        location: snafu::Location,
        path: PathBuf,
    },

    #[snafu(display("Path is read only: {path:?}"))]
    ReadOnly {
        #[snafu(implicit)]
        location: snafu::Location,
        path: PathBuf,
    },

    #[snafu(display("Failed to check read-only status for {path:?}"))]
    ReadOnlyCheck {
        #[snafu(implicit)]
        location: snafu::Location,
        #[snafu(source(from(anyhow::Error, anyhow::Error::into_boxed_dyn_error)))]
        source: Box<dyn std::error::Error + Send + Sync + 'static>,
        path: PathBuf,
    },

    #[snafu(display("Failed to create backup for {path:?}"))]
    BackupCreate {
        #[snafu(implicit)]
        location: snafu::Location,
        source: std::io::Error,
        path: PathBuf,
    },

    #[snafu(display("Failed to persist backup for {path:?}"))]
    BackupPersist {
        #[snafu(implicit)]
        location: snafu::Location,
        source: tempfile::PathPersistError,
        path: PathBuf,
    },

    #[snafu(display("Failed to create backup file for {path:?}"))]
    BackupTempfile {
        #[snafu(implicit)]
        location: snafu::Location,
        source: std::io::Error,
        path: PathBuf,
    },

    #[snafu(display("Backup task failed for {path:?}"))]
    BackupTask {
        #[snafu(implicit)]
        location: snafu::Location,
        source: tokio::task::JoinError,
        path: PathBuf,
    },

    #[snafu(display("Failed to create file {path:?}"))]
    CreateFile {
        #[snafu(implicit)]
        location: snafu::Location,
        source: std::io::Error,
        path: PathBuf,
    },

    #[snafu(display("Failed to write file {path:?}"))]
    WriteFile {
        #[snafu(implicit)]
        location: snafu::Location,
        source: std::io::Error,
        path: PathBuf,
    },

    #[snafu(display("Failed to sync file {path:?}"))]
    SyncFile {
        #[snafu(implicit)]
        location: snafu::Location,
        source: std::io::Error,
        path: PathBuf,
    },

    #[snafu(display("Failed to restore backup for {path:?}"))]
    RestoreBackup {
        #[snafu(implicit)]
        location: snafu::Location,
        source: std::io::Error,
        path: PathBuf,
    },
}

pub fn save_buffer(buffer: Arc<RwLock<Buffer>>, dispatch: DispatchBus) {
    let (buffer_id, url, text, last_saved_time) = {
        let guard = buffer.read();
        (guard.id, guard.url.clone(), guard.rope.clone(), guard.last_saved_time)
    };

    tokio::spawn(async move {
        match save_buffer_impl(url, text, last_saved_time, false).await {
            Ok(save_time) => {
                let mut guard = buffer.write();
                guard.exists = true;
                guard.last_saved_time = Some(save_time);
                dispatch.dispatch_event::<SavedBuffer>(buffer_id);
            }
            Err(err) => {
                tracing::error!("Failed to save buffer {buffer_id}: {err:#}");
            }
        }
    });
}

async fn save_buffer_impl(
    url: Url,
    text: Rope,
    last_saved_time: Option<SystemTime>,
    force: bool,
) -> Result<SystemTime, SaveBufferError> {
    let mut path = url
        .to_file_path()
        .map_err(|_| SaveBufferError::InvalidUrl { location: location!(), url: url.clone() })?;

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

    if let Some(parent) = write_path.parent() {
        if tokio::fs::metadata(parent).await.is_err() {
            tokio::fs::create_dir_all(parent)
                .await
                .context(CreateParentDirSnafu { path: parent.to_path_buf() })?;
        }
    }

    if !force {
        if let Ok(metadata) = tokio::fs::metadata(&write_path).await {
            if let Ok(mtime) = metadata.modified() {
                if last_saved_time.map_or(false, |saved| saved < mtime) {
                    return ModifiedExternallySnafu { path: write_path.clone() }.fail();
                }
            }
        }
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
        dst.write_all(text.to_string().as_bytes())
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
                if let Ok(metadata) = std::fs::metadata(&backup) {
                    let _ = std::fs::set_permissions(&write_path, metadata.permissions());
                }
                let _ = std::fs::remove_file(backup);
            })
            .await;
        }
    }

    write_result?;

    let save_time = match tokio::fs::metadata(&write_path).await {
        Ok(metadata) => metadata.modified().unwrap_or_else(|_| SystemTime::now()),
        Err(_) => SystemTime::now(),
    };

    Ok(save_time)
}
