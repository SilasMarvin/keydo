//! Reaching the system clipboard.

use std::borrow::Cow;
use std::io::Read;
use std::io::Write;
use std::process::Child;
use std::process::Stdio;
use std::time::Duration;
use std::time::Instant;

/// How long a clipboard write may run before it is killed. Writes are fire and forget, off the
/// main loop, so nothing is waiting on this.
const WRITE_TIMEOUT: Duration = Duration::from_secs(5);

/// How long a clipboard read may run before it is killed.
///
/// Reads happen on the main loop, where they hold up every window this server draws, so they get a
/// far shorter budget than writes. A read that runs out of time falls back to [`ClipboardCache`].
const READ_TIMEOUT: Duration = Duration::from_secs(2);

/// How long [`ClipboardProvider::detect`] waits for the `xsel` probe.
#[cfg(not(any(windows, target_os = "macos")))]
const PROBE_TIMEOUT: Duration = Duration::from_millis(250);

const POLL_INTERVAL: Duration = Duration::from_millis(5);

/// Which of the system's selections to operate on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClipboardTarget {
    /// The clipboard proper: X11 `CLIPBOARD`, OSC 52 `c`.
    System,
    /// The primary selection: X11 `PRIMARY`, OSC 52 `p`.
    Primary,
}

#[derive(Debug)]
pub enum ClipboardError {
    Spawn { command: String, source: std::io::Error },
    TimedOut { command: String, timeout: Duration },
    CommandFailed { command: String, stderr: String },
    StdinWrite { command: String, source: std::io::Error },
    NotUtf8 { command: String },
    ReadingNotSupported { provider: String },
}

impl std::fmt::Display for ClipboardError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Spawn { command, .. } => {
                write!(f, "Could not run the clipboard command {command}")
            }
            Self::TimedOut { command, timeout } => {
                write!(f, "The clipboard command {command} did not finish within {timeout:?}")
            }
            Self::CommandFailed { command, stderr } => {
                write!(f, "Could not complete the clipboard command {command}: {stderr}")
            }
            Self::StdinWrite { command, .. } => {
                write!(f, "Could not write to the stdin of the clipboard command {command}")
            }
            Self::NotUtf8 { command } => {
                write!(f, "The output of the clipboard command {command} is not UTF-8")
            }
            Self::ReadingNotSupported { provider } => {
                write!(f, "{provider} does not support reading the clipboard")
            }
        }
    }
}

impl std::error::Error for ClipboardError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Spawn { source, .. } | Self::StdinWrite { source, .. } => Some(source),
            _ => None,
        }
    }
}

pub type ClipboardResult<T> = Result<T, ClipboardError>;

/// What [`ClipboardProvider::write`] managed to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WriteOutcome {
    /// The provider set the system clipboard itself. Nothing further to do.
    Written,
    /// The provider cannot reach a clipboard from this process. The caller must send
    /// [`osc52_sequence`] to the terminal that owns the session.
    DelegateToTerminal,
}

/// A single external command, e.g. `wl-copy --type text/plain`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClipboardCommand {
    pub command: Cow<'static, str>,
    pub args: Cow<'static, [Cow<'static, str>]>,
}

/// The commands a provider uses. `read` pulls the clipboard into keydo; `write` pushes keydo's
/// content out to it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandProvider {
    pub read: ClipboardCommand,
    pub write: ClipboardCommand,
    pub read_primary: Option<ClipboardCommand>,
    pub write_primary: Option<ClipboardCommand>,
}

/// How keydo reaches the system clipboard.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClipboardProvider {
    /// macOS `pbcopy`/`pbpaste`.
    Pasteboard,
    /// Wayland `wl-copy`/`wl-paste`.
    Wayland,
    /// X11 via `xclip`.
    XClip,
    /// X11 via `xsel`.
    XSel,
    /// WSL via `win32yank.exe`.
    Win32Yank,
    /// tmux's own buffer.
    Tmux,
    /// Termux (Android) via `termux-clipboard-{get,set}`.
    Termux,
    /// OSC 52. Write-only, delegated to the client that owns the terminal.
    Termcode,
    /// User-supplied commands.
    Custom(CommandProvider),
    /// No clipboard access at all. Writes are dropped, reads fail.
    None,
}

impl ClipboardProvider {
    /// Pick a provider for this machine.
    #[cfg(target_os = "macos")]
    pub fn detect() -> Self {
        use keydo_stdx::env::binary_exists;
        use keydo_stdx::env::env_var_is_set;

        if env_var_is_set("TMUX") && binary_exists("tmux") {
            Self::Tmux
        } else if binary_exists("pbcopy") && binary_exists("pbpaste") {
            Self::Pasteboard
        } else {
            Self::Termcode
        }
    }

    /// See the macOS [`detect`](Self::detect) for the shared rationale.
    #[cfg(windows)]
    pub fn detect() -> Self {
        use keydo_stdx::env::binary_exists;

        if binary_exists("win32yank.exe") { Self::Win32Yank } else { Self::Termcode }
    }

    /// See the macOS [`detect`](Self::detect) for the shared rationale.
    #[cfg(not(any(windows, target_os = "macos")))]
    pub fn detect() -> Self {
        use keydo_stdx::env::binary_exists;
        use keydo_stdx::env::env_var_is_set;

        if binary_exists("termux-clipboard-set") && binary_exists("termux-clipboard-get") {
            Self::Termux
        } else if env_var_is_set("TMUX") && binary_exists("tmux") {
            Self::Tmux
        } else if env_var_is_set("WEZTERM_UNIX_SOCKET") && binary_exists("wezterm") {
            Self::Termcode
        } else if env_var_is_set("WAYLAND_DISPLAY")
            && binary_exists("wl-copy")
            && binary_exists("wl-paste")
        {
            Self::Wayland
        } else if env_var_is_set("DISPLAY") && binary_exists("xclip") {
            Self::XClip
        } else if env_var_is_set("DISPLAY") && binary_exists("xsel") && xsel_works() {
            Self::XSel
        } else if binary_exists("win32yank.exe") {
            Self::Win32Yank
        } else {
            Self::Termcode
        }
    }

    /// A short name for this provider, for diagnostics.
    pub fn name(&self) -> Cow<'_, str> {
        match self {
            Self::Pasteboard => "pasteboard (pbcopy+pbpaste)".into(),
            Self::Wayland => "wayland (wl-copy+wl-paste)".into(),
            Self::XClip => "x-clip (xclip)".into(),
            Self::XSel => "x-sel (xsel)".into(),
            Self::Win32Yank => "win32-yank (win32yank.exe)".into(),
            Self::Tmux => "tmux (tmux)".into(),
            Self::Termux => "termux (termux-clipboard)".into(),
            Self::Termcode => "termcode (OSC 52)".into(),
            Self::Custom(provider) => {
                format!("custom ({}+{})", provider.write.command, provider.read.command).into()
            }
            Self::None => "none".into(),
        }
    }

    /// The commands this provider drives, or `None` for the providers that do not shell out.
    fn commands(&self) -> Option<&'static CommandProvider> {
        match self {
            Self::Pasteboard => Some(&PASTEBOARD),
            Self::Wayland => Some(&WL_CLIPBOARD),
            Self::XClip => Some(&XCLIP),
            Self::XSel => Some(&XSEL),
            Self::Win32Yank => Some(&WIN32_YANK),
            Self::Tmux => Some(&TMUX),
            Self::Termux => Some(&TERMUX),
            Self::Termcode | Self::None | Self::Custom(_) => None,
        }
    }

    /// Read the clipboard. Blocking; call from a worker thread.
    pub fn read(&self, target: ClipboardTarget) -> ClipboardResult<String> {
        let provider = match self {
            Self::Custom(provider) => provider,
            Self::Termcode | Self::None => {
                return Err(ClipboardError::ReadingNotSupported {
                    provider: self.name().into_owned(),
                });
            }
            builtin => builtin.commands().expect("non-command providers are matched above"),
        };

        let command = match target {
            ClipboardTarget::System => &provider.read,
            ClipboardTarget::Primary => match provider.read_primary.as_ref() {
                Some(command) => command,
                // Not `Ok("")`. A platform with no primary selection has nothing to report.
                None => {
                    return Err(ClipboardError::ReadingNotSupported {
                        provider: self.name().into_owned(),
                    });
                }
            },
        };

        let stdout = run(command, None, true, READ_TIMEOUT)?;
        String::from_utf8(stdout)
            .map_err(|_| ClipboardError::NotUtf8 { command: command.command.to_string() })
    }

    /// Write `content` to the clipboard. Blocking; call from a worker thread.
    pub fn write(&self, content: &str, target: ClipboardTarget) -> ClipboardResult<WriteOutcome> {
        let provider = match self {
            Self::Custom(provider) => provider,
            Self::Termcode => return Ok(WriteOutcome::DelegateToTerminal),
            Self::None => return Ok(WriteOutcome::Written),
            builtin => builtin.commands().expect("non-command providers are matched above"),
        };

        let command = match target {
            ClipboardTarget::System => &provider.write,
            ClipboardTarget::Primary => match provider.write_primary.as_ref() {
                Some(command) => command,
                None => return Ok(WriteOutcome::Written),
            },
        };

        run(command, Some(content), false, WRITE_TIMEOUT)?;
        Ok(WriteOutcome::Written)
    }
}

/// What keydo last put on the system clipboard.
#[derive(Debug, Default)]
pub struct ClipboardCache {
    system: String,
    primary: String,
}

impl ClipboardCache {
    pub fn get(&self, target: ClipboardTarget) -> &str {
        match target {
            ClipboardTarget::System => &self.system,
            ClipboardTarget::Primary => &self.primary,
        }
    }

    pub fn set(&mut self, target: ClipboardTarget, content: String) {
        match target {
            ClipboardTarget::System => self.system = content,
            ClipboardTarget::Primary => self.primary = content,
        }
    }
}

/// The OSC 52 sequence that sets `target` to `content`.
pub fn osc52_sequence(content: &str, target: ClipboardTarget) -> String {
    let selection = match target {
        ClipboardTarget::System => 'c',
        ClipboardTarget::Primary => 'p',
    };
    format!("\x1b]52;{};{}\x07", selection, base64_encode(content.as_bytes()))
}

/// RFC 4648 base64 with padding.
fn base64_encode(input: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b = [chunk[0], chunk.get(1).copied().unwrap_or(0), chunk.get(2).copied().unwrap_or(0)];
        let bits = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);

        out.push(ALPHABET[(bits >> 18 & 0x3f) as usize] as char);
        out.push(ALPHABET[(bits >> 12 & 0x3f) as usize] as char);
        out.push(if chunk.len() > 1 { ALPHABET[(bits >> 6 & 0x3f) as usize] as char } else { '=' });
        out.push(if chunk.len() > 2 { ALPHABET[(bits & 0x3f) as usize] as char } else { '=' });
    }
    out
}

/// Whether `xsel` can actually reach a selection, as opposed to merely being installed.
#[cfg(not(any(windows, target_os = "macos")))]
fn xsel_works() -> bool {
    let Ok(child) = std::process::Command::new("xsel")
        .args(["-o", "-b"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    else {
        return false;
    };

    matches!(wait_bounded(child, PROBE_TIMEOUT), Ok(status) if status.success())
}

/// Wait for `child`, killing it if it outlives `timeout`.
fn wait_bounded(mut child: Child, timeout: Duration) -> std::io::Result<std::process::ExitStatus> {
    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Ok(status),
            Ok(None) if Instant::now() < deadline => std::thread::sleep(POLL_INTERVAL),
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(std::io::Error::new(std::io::ErrorKind::TimedOut, "timed out"));
            }
            Err(err) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(err);
            }
        }
    }
}

/// Run a clipboard command, optionally feeding it `input` and optionally capturing its stdout.
fn run(
    command: &ClipboardCommand,
    input: Option<&str>,
    capture_output: bool,
    timeout: Duration,
) -> ClipboardResult<Vec<u8>> {
    let name = command.command.as_ref();

    let mut builder = std::process::Command::new(name);
    builder
        .args(command.args.iter().map(AsRef::as_ref))
        .stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(if capture_output { Stdio::piped() } else { Stdio::null() })
        .stderr(Stdio::piped());

    // Detach the child into its own session. Without this a clipboard command inherits the
    // editor's process group, and one that touches the terminal can steal it.
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;

        unsafe {
            builder.pre_exec(|| match libc::setsid() {
                -1 => Err(std::io::Error::last_os_error()),
                _ => Ok(()),
            });
        }
    }

    let mut child = builder
        .spawn()
        .map_err(|source| ClipboardError::Spawn { command: name.to_string(), source })?;

    if let Some(input) = input {
        let mut stdin = child.stdin.take().expect("stdin is piped when input is Some");
        stdin
            .write_all(input.as_bytes())
            .map_err(|source| ClipboardError::StdinWrite { command: name.to_string(), source })?;
        // Explicit: the child waits on EOF, which only arrives when this handle drops.
        drop(stdin);
    }

    // Drain the pipes on their own threads, concurrently with the wait.
    let stdout_reader = child.stdout.take().map(drain);
    let stderr_reader = child.stderr.take().map(drain);

    let status = wait_bounded(child, timeout).map_err(|err| {
        if err.kind() == std::io::ErrorKind::TimedOut {
            ClipboardError::TimedOut { command: name.to_string(), timeout }
        } else {
            ClipboardError::Spawn { command: name.to_string(), source: err }
        }
    })?;

    let stdout = join(stdout_reader);
    let stderr = join(stderr_reader);

    if !status.success() {
        return Err(ClipboardError::CommandFailed {
            command: name.to_string(),
            stderr: String::from_utf8_lossy(&stderr).into_owned(),
        });
    }

    Ok(stdout)
}

/// Read `pipe` to EOF on its own thread. See the call site in [`run`] for why this is concurrent.
fn drain(mut pipe: impl Read + Send + 'static) -> std::thread::JoinHandle<Vec<u8>> {
    std::thread::spawn(move || {
        let mut buffer = Vec::new();
        let _ = pipe.read_to_end(&mut buffer);
        buffer
    })
}

/// Collect a [`drain`] thread's output, treating a panicked reader as empty.
fn join(reader: Option<std::thread::JoinHandle<Vec<u8>>>) -> Vec<u8> {
    reader.and_then(|handle| handle.join().ok()).unwrap_or_default()
}

macro_rules! command_provider {
    (
        $name:ident,
        read => $read:literal $(, $read_arg:literal )* ;
        write => $write:literal $(, $write_arg:literal )* ;
        $(
            read_primary => $read_primary:literal $(, $read_primary_arg:literal )* ;
            write_primary => $write_primary:literal $(, $write_primary_arg:literal )* ;
        )?
    ) => {
        const $name: CommandProvider = CommandProvider {
            read: ClipboardCommand {
                command: Cow::Borrowed($read),
                args: Cow::Borrowed(&[ $( Cow::Borrowed($read_arg) ),* ]),
            },
            write: ClipboardCommand {
                command: Cow::Borrowed($write),
                args: Cow::Borrowed(&[ $( Cow::Borrowed($write_arg) ),* ]),
            },
            read_primary: {
                #[allow(unused_mut, unused_assignments)]
                let mut value = None;
                $( value = Some(ClipboardCommand {
                    command: Cow::Borrowed($read_primary),
                    args: Cow::Borrowed(&[ $( Cow::Borrowed($read_primary_arg) ),* ]),
                }); )?
                value
            },
            write_primary: {
                #[allow(unused_mut, unused_assignments)]
                let mut value = None;
                $( value = Some(ClipboardCommand {
                    command: Cow::Borrowed($write_primary),
                    args: Cow::Borrowed(&[ $( Cow::Borrowed($write_primary_arg) ),* ]),
                }); )?
                value
            },
        };
    };
}

command_provider! {
    PASTEBOARD,
    read => "pbpaste";
    write => "pbcopy";
}

command_provider! {
    WL_CLIPBOARD,
    read => "wl-paste", "--no-newline";
    write => "wl-copy", "--type", "text/plain";
    read_primary => "wl-paste", "-p", "--no-newline";
    write_primary => "wl-copy", "-p", "--type", "text/plain";
}

command_provider! {
    XCLIP,
    read => "xclip", "-o", "-selection", "clipboard";
    write => "xclip", "-i", "-selection", "clipboard";
    read_primary => "xclip", "-o";
    write_primary => "xclip", "-i";
}

command_provider! {
    XSEL,
    read => "xsel", "-o", "-b";
    write => "xsel", "-i", "-b";
    read_primary => "xsel", "-o";
    write_primary => "xsel", "-i";
}

command_provider! {
    WIN32_YANK,
    read => "win32yank.exe", "-o", "--lf";
    write => "win32yank.exe", "-i", "--crlf";
}

command_provider! {
    TMUX,
    read => "tmux", "save-buffer", "-";
    write => "tmux", "load-buffer", "-w", "-";
}

command_provider! {
    TERMUX,
    read => "termux-clipboard-get";
    write => "termux-clipboard-set";
}

#[cfg(test)]
mod tests;
