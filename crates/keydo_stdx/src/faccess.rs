use std::path::Path;

pub async fn readonly(path: &Path) -> anyhow::Result<bool> {
    let metadata = match tokio::fs::metadata(path).await {
        Ok(metadata) => metadata,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(err) => return Err(err.into()),
    };
    Ok(metadata.permissions().readonly())
}

pub async fn hardlink_count(path: &Path) -> anyhow::Result<u64> {
    let metadata = tokio::fs::metadata(path).await?;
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
