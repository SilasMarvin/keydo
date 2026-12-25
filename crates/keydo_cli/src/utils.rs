use std::ffi::OsStr;
use std::fs::OpenOptions;
use std::io;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::path::PathBuf;
use std::process::Child;
use std::process::Command;
use std::process::Stdio;

use keydo_types::ServerId;

use crate::editor::EDITOR;

/// Shells can leave the leading `~` in `--config=~/...` unexpanded.
pub fn expand_home(path: &Path, home: Option<&OsStr>) -> Option<PathBuf> {
    match path.strip_prefix("~") {
        Ok(rest) => home.map(|home| Path::new(home).join(rest)),
        Err(_) => Some(path.to_path_buf()),
    }
}

/// Starts the workspace server in a new session without the client's terminal.
pub fn spawn_detached_keydo_server(server_id: ServerId) -> io::Result<Child> {
    let mut cmd = Command::new(EDITOR);
    cmd.arg("--server").arg(server_id.to_string());

    cmd.stdin(Stdio::null());
    match open_log_output() {
        Ok((stdout, stderr)) => {
            cmd.stdout(stdout).stderr(stderr);
        }
        Err(_) => {
            cmd.stdout(Stdio::null()).stderr(Stdio::null());
        }
    }

    // SAFETY: Only async-signal-safe operations may run between fork and exec.
    unsafe {
        cmd.pre_exec(|| {
            if libc::setsid() == -1 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }

    cmd.spawn()
}

fn open_log_output() -> io::Result<(Stdio, Stdio)> {
    let path = std::env::var("KEYDO_LOG_PATH")
        .map(PathBuf::from)
        .unwrap_or_else(|_| keydo_loader::config::default_log_path());
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let file = OpenOptions::new().create(true).append(true).open(path)?;
    let stdout = file.try_clone()?;
    Ok((Stdio::from(stdout), Stdio::from(file)))
}
