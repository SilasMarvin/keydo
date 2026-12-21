use std::path::Path;
use std::path::PathBuf;

use snafu::Location;
use snafu::ResultExt;
use snafu::Snafu;
use snafu::location;

#[derive(Debug, Snafu)]
#[snafu(visibility(pub(crate)))]
#[non_exhaustive]
pub enum FaccessError {
    #[snafu(display("Failed to read metadata for {path:?}"))]
    #[non_exhaustive]
    Metadata {
        path: PathBuf,
        source: std::io::Error,
        #[snafu(implicit)]
        location: Location,
    },

    #[snafu(display("Failed to set permissions for {path:?}"))]
    #[non_exhaustive]
    SetPermissions {
        path: PathBuf,
        source: std::io::Error,
        #[snafu(implicit)]
        location: Location,
    },
}

pub async fn readonly(path: &Path) -> Result<bool, FaccessError> {
    let metadata = match tokio::fs::metadata(path).await {
        Ok(metadata) => metadata,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(err) => {
            return Err(FaccessError::Metadata {
                path: path.to_path_buf(),
                source: err,
                location: location!(),
            });
        }
    };
    Ok(metadata.permissions().readonly())
}

pub async fn hardlink_count(path: &Path) -> Result<u64, FaccessError> {
    let metadata =
        tokio::fs::metadata(path).await.context(MetadataSnafu { path: path.to_path_buf() })?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;
        Ok(metadata.nlink() as u64)
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt as _;
        Ok(metadata.number_of_links())
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = metadata;
        Ok(2)
    }
}

pub fn copy_metadata(from: &Path, to: &Path) -> Result<(), FaccessError> {
    let metadata = std::fs::metadata(from).context(MetadataSnafu { path: from.to_path_buf() })?;
    std::fs::set_permissions(to, metadata.permissions())
        .context(SetPermissionsSnafu { path: to.to_path_buf() })?;
    Ok(())
}
