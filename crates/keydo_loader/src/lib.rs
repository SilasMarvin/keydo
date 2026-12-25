pub mod config;

use std::path::Path;
use std::path::PathBuf;
use std::sync::LazyLock;

use keydo_stdx::env::current_working_dir;
use keydo_stdx::path;

static RUNTIME_DIRS: LazyLock<Vec<PathBuf>> = LazyLock::new(prioritize_runtime_dirs);

fn prioritize_runtime_dirs() -> Vec<PathBuf> {
    let mut rt_dirs = vec![config::cache_runtime_dir(), config::user_runtime_dir()];

    if let Ok(dir) = std::env::var("KEYDO_RUNTIME") {
        let dir = path::expand_tilde(Path::new(&dir));
        rt_dirs.push(path::normalize(dir));
    }

    // If this variable is set during build time, it will always be included
    // in the lookup list. This allows downstream packagers to set a fallback
    // directory to a location that is conventional on their distro so that they
    // need not resort to a wrapper script or a global environment variable.
    if let Some(dir) = std::option_env!("KEYDO_DEFAULT_RUNTIME") {
        rt_dirs.push(dir.into());
    }

    // fallback to location of the executable being run
    // canonicalize the path in case the executable is symlinked
    if let Some(exe_rt_dir) = std::env::current_exe()
        .ok()
        .and_then(|path| dunce::canonicalize(path).ok())
        .and_then(|path| path.parent().map(|path| path.to_path_buf().join("runtime")))
    {
        rt_dirs.push(exe_rt_dir);
    }
    rt_dirs
}

/// Filesystem search order for grammar libraries.
pub fn runtime_dirs() -> &'static [PathBuf] {
    &RUNTIME_DIRS
}

/// The first file at `rel_path` in [`runtime_dirs`], if any has one.
pub fn find_runtime_file(rel_path: &Path) -> Option<PathBuf> {
    RUNTIME_DIRS.iter().find_map(|rt_dir| {
        let path = rt_dir.join(rel_path);
        if path.exists() { Some(path) } else { None }
    })
}

/// Searches for a workspace from the current directory.
pub fn find_workspace() -> (PathBuf, bool) {
    let current_dir = current_working_dir();
    find_workspace_in(current_dir)
}

/// Returns the nearest workspace root and whether the search fell back to `dir`.
pub fn find_workspace_in(dir: impl AsRef<Path>) -> (PathBuf, bool) {
    let dir = dir.as_ref();
    for ancestor in dir.ancestors() {
        if ancestor.join(".git").exists()
            || ancestor.join(".svn").exists()
            || ancestor.join(".jj").exists()
            || ancestor.join(".keydo").exists()
        {
            return (canonicalize_workspace_root(ancestor), false);
        }
    }

    (canonicalize_workspace_root(dir), true)
}

fn canonicalize_workspace_root(path: &Path) -> PathBuf {
    dunce::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}
