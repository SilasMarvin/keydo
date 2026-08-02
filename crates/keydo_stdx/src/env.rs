use std::path::PathBuf;

pub fn current_working_dir() -> PathBuf {
    std::env::current_dir().unwrap_or_else(|_| std::env::temp_dir())
}

pub fn which(binary: &str) -> std::io::Result<PathBuf> {
    let path_var = std::env::var_os("PATH")
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, "PATH is not set"))?;

    for dir in std::env::split_paths(&path_var) {
        let candidate = dir.join(binary);
        if candidate.exists() {
            return Ok(candidate);
        }
    }

    Err(std::io::Error::new(std::io::ErrorKind::NotFound, format!("{} not found in PATH", binary)))
}

pub fn binary_exists(binary: &str) -> bool {
    which(binary).is_ok()
}

pub fn env_var_is_set(name: &str) -> bool {
    std::env::var_os(name).is_some()
}
