use std::path::PathBuf;
use std::sync::Arc;
use std::time::SystemTime;

use anyhow::Context as _;
use parking_lot::RwLock;
use ropey::Rope;
use tokio::io::AsyncWriteExt;
use url::Url;

use crate::buffer::Buffer;
use crate::buffer::SavedBuffer;
use crate::dispatch::DispatchBus;

// TODO: Create a snafu error type for this module and replace the anyhow::Result with it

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
) -> anyhow::Result<SystemTime> {
    let mut path = url
        .to_file_path()
        .map_err(|_| anyhow::anyhow!("Only file:// URLs are supported for saving"))?;

    if let Ok(canon) = tokio::task::spawn_blocking({
        let path = path.clone();
        move || std::fs::canonicalize(path)
    })
    .await
    {
        if let Ok(canon) = canon {
            path = canon;
        }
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
            tokio::fs::create_dir_all(parent).await?;
        }
    }

    if !force {
        if let Ok(metadata) = tokio::fs::metadata(&write_path).await {
            if let Ok(mtime) = metadata.modified() {
                if last_saved_time.map_or(false, |saved| saved < mtime) {
                    anyhow::bail!(
                        "File modified by an external process; use a force save to overwrite"
                    );
                }
            }
        }
    }

    if keydo_stdx::faccess::readonly(&write_path).await? {
        anyhow::bail!(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "Path is read only"
        ));
    }

    let is_hardlink = keydo_stdx::faccess::hardlink_count(&write_path).await.unwrap_or(2) > 1;
    let backup: Option<PathBuf> = if tokio::fs::metadata(&write_path).await.is_ok() {
        let path_ = write_path.clone();
        tokio::task::spawn_blocking(move || -> Option<PathBuf> {
            let mut builder = tempfile::Builder::new();
            builder.prefix(path_.file_name()?);
            builder.suffix(".bck");

            let backup_path = if is_hardlink {
                builder
                    .make_in(path_.parent()?, |backup| std::fs::copy(&path_, backup))
                    .ok()?
                    .into_temp_path()
            } else {
                builder
                    .make_in(path_.parent()?, |backup| std::fs::rename(&path_, backup))
                    .ok()?
                    .into_temp_path()
            };

            backup_path.keep().ok()
        })
        .await
        .ok()
        .flatten()
    } else {
        None
    };

    let write_result: anyhow::Result<_> = async {
        let mut dst = tokio::fs::File::create(&write_path).await?;
        dst.write_all(text.to_string().as_bytes()).await?;
        dst.sync_all().await?;
        Ok(())
    }
    .await;

    if let Some(backup) = backup {
        if is_hardlink {
            if write_result.is_err() {
                tokio::fs::copy(&backup, &write_path)
                    .await
                    .context("Failed to restore backup on write failure")?;
            }

            let _ = tokio::fs::remove_file(backup).await;
        } else if write_result.is_err() {
            tokio::fs::rename(&backup, &write_path)
                .await
                .context("Failed to restore backup on write failure")?;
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
