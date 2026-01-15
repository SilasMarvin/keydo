use std::fs::OpenOptions;
use std::io;
#[cfg(unix)]
use std::os::unix::process::CommandExt;
#[cfg(windows)]
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::Child;
use std::process::Command;
use std::process::Stdio;

/// Spawns a keydo_server detached from the current parent process.
///
/// # Safety
/// - Redirects stdio to null to prevent holding onto terminal handles.
/// - On Windows, uses creation flags to break the console link.
/// - On Unix, uses `setsid` to create a new session.
///
/// TODO: TBH I got this from perplexity -- this should be reviewed by someone who knows what they
/// are doing and tested on windows.
pub fn spawn_detached_keydo_server(server_id: u32) -> io::Result<Child> {
    let mut cmd = Command::new("keydo_user_instance");
    cmd.arg("--server").arg(server_id.to_string());

    // CRITICAL: Always redirect standard IO for detached processes.
    // If you don't, the child may inherit the parent's TTY, causing it to
    // steal input or hang when the parent exits.
    cmd.stdin(Stdio::null());
    match open_log_output() {
        Ok((stdout, stderr)) => {
            cmd.stdout(stdout).stderr(stderr);
        }
        Err(_) => {
            cmd.stdout(Stdio::null()).stderr(Stdio::null());
        }
    }

    // Windows-specific detachment
    #[cfg(windows)]
    {
        // DETACHED_PROCESS (0x00000008)
        // For GUI apps or pure background tasks, this is sufficient.
        // It prevents the child from inheriting the parent's console.
        const DETACHED_PROCESS: u32 = 0x00000008;

        // CREATE_NEW_PROCESS_GROUP (0x00000200)
        // Prevents the child from receiving Ctrl+C signals sent to the parent.
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x00000200;

        // CREATE_NO_WINDOW (0x08000000)
        // Optional: If you strictly want no window to appear (even for console apps).
        // const CREATE_NO_WINDOW: u32 = 0x08000000;

        cmd.creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP);
    }

    // Unix-specific detachment
    #[cfg(unix)]
    {
        // Use pre_exec to run setsid() in the child before it execs.
        // This puts the child in a new session, detaching it from the controlling terminal.
        unsafe {
            cmd.pre_exec(|| {
                // setsid() creates a new session and makes the process the session leader.
                // It fails if the calling process is already a process group leader,
                // but for a newly spawned child, this is generally safe.
                if libc::setsid() == -1 {
                    return Err(io::Error::last_os_error());
                }
                Ok(())
            });
        }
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
