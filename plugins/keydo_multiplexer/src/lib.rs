//! [`Multiplexer`]s for zellij, tmux and Rex, and [`detect`] to pick the one keydo runs in.

use std::ffi::OsStr;
use std::process::Child;
use std::process::Command;
use std::process::Stdio;
use std::sync::Arc;
use std::sync::mpsc;
use std::time::Duration;

use keydo_core::multiplexer::ClientEnv;
use keydo_core::multiplexer::LaunchMode;
use keydo_core::multiplexer::Multiplexer;
use keydo_core::multiplexer::MultiplexerError;
use keydo_core::multiplexer::PaneRequest;

/// The multiplexer the `kdc` that started the server runs in: zellij, then tmux, then Rex.
///
/// Outside all three, opening a pane fails with an error naming them.
pub fn detect() -> Arc<dyn Multiplexer> {
    match detected(|name| std::env::var_os(name).is_some()) {
        Some(Detected::Zellij) => Arc::new(Zellij),
        Some(Detected::Tmux) => Arc::new(Tmux),
        Some(Detected::Rex) => Arc::new(Rex),
        None => Arc::new(Unsupported),
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Detected {
    Zellij,
    Tmux,
    Rex,
}

fn detected(is_set: impl Fn(&str) -> bool) -> Option<Detected> {
    if is_set("ZELLIJ") {
        Some(Detected::Zellij)
    } else if is_set("TMUX") {
        Some(Detected::Tmux)
    } else if is_set("REX_BLOCK") {
        Some(Detected::Rex)
    } else {
        None
    }
}

struct Unsupported;

impl Multiplexer for Unsupported {
    fn open_pane(&self, _pane: PaneRequest<'_>) -> Result<(), MultiplexerError> {
        Err(MultiplexerError::other("keydo opens panes only inside zellij, tmux or Rex"))
    }
}

/// Opens floats with `zellij run -f` and new panes with `zellij run`.
#[derive(Debug, Clone, Copy, Default)]
pub struct Zellij;

impl Zellij {
    fn command(pane: PaneRequest<'_>) -> Command {
        let mut command = Command::new("zellij");
        command.arg("run");
        if pane.mode == LaunchMode::Float {
            command.args(["-f", "--width", "90%", "--height", "90%", "--x", "5%", "--y", "5%"]);
        }
        command.args(["-c", "--name", "keydo", "--", "bash", "-c", pane.script]);
        target_client(&mut command, "ZELLIJ", pane.client_env);
        command
    }
}

impl Multiplexer for Zellij {
    fn open_pane(&self, pane: PaneRequest<'_>) -> Result<(), MultiplexerError> {
        run(Self::command(pane))
    }
}

/// Opens floats with `tmux display-popup` and new panes with `tmux split-window`.
#[derive(Debug, Clone, Copy, Default)]
pub struct Tmux;

impl Tmux {
    fn command(pane: PaneRequest<'_>) -> Command {
        let mut command = Command::new("tmux");
        if pane.mode == LaunchMode::Float {
            command.args(["display-popup", "-E", "-w", "90%", "-h", "90%"]);
        } else {
            command.arg("split-window");
        }
        command.args(["bash", "-c", pane.script]);
        target_client(&mut command, "TMUX", pane.client_env);
        command
    }

    /// Floats run in the background, since `display-popup` returns only when the popup exits.
    fn launch(mode: LaunchMode) -> Launch {
        if mode == LaunchMode::Float { Launch::Background } else { Launch::Wait }
    }
}

impl Multiplexer for Tmux {
    fn open_pane(&self, pane: PaneRequest<'_>) -> Result<(), MultiplexerError> {
        match Self::launch(pane.mode) {
            Launch::Wait => run(Self::command(pane)),
            Launch::Background => background(Self::command(pane)),
        }
    }
}

/// Opens floats as a floating layer and new panes with `rex split`, both with keydo's `PATH`.
#[derive(Debug, Clone, Copy, Default)]
pub struct Rex;

/// Rex has no command for a floating layer, so a float is this script run by `rex do`.
const REX_FLOAT_LUA: &str = r#"
local block = assert(rex.session.describe_block { block_id = rex.block_id }).block
assert(rex.session.new_layer {
    window_id = block.window_id,
    bounds = { 0.05, 0.05, 0.90, 0.90 },
    focus = true,
    layout = rex.layout.block {
        flavor = "com.superlogical.terminal.shell",
        options = {
            command = { "bash", "-c", rex.args.script },
            env = { PATH = os.getenv("PATH") },
        },
    },
})
"#;

impl Rex {
    fn command(pane: PaneRequest<'_>) -> Command {
        let mut command = Command::new("rex");
        command.arg("--autostart=false");
        if pane.mode == LaunchMode::Float {
            let args = serde_json::json!({ "script": pane.script }).to_string();
            command.args(["do", "-e", REX_FLOAT_LUA, "--args", &args]);
        } else {
            command.args(["split", "--env", "PATH", "--", "bash", "-c", pane.script]);
        }
        target_client(&mut command, "REX_", pane.client_env);
        command
    }
}

impl Multiplexer for Rex {
    fn open_pane(&self, pane: PaneRequest<'_>) -> Result<(), MultiplexerError> {
        run(Self::command(pane))
    }
}

/// Replaces the variables starting with `prefix` that `command` would inherit from the server with
/// the client's, since the pane the server was started from may have closed.
fn target_client(command: &mut Command, prefix: &str, client_env: &ClientEnv) {
    let named = |name: &OsStr| name.as_encoded_bytes().starts_with(prefix.as_bytes());
    for (name, _) in std::env::vars_os().filter(|(name, _)| named(name)) {
        command.env_remove(name);
    }
    command.envs(client_env.iter().filter(|(name, _)| named(name)));
}

#[derive(Debug, PartialEq, Eq)]
enum Launch {
    /// The command returns once the pane exists.
    Wait,
    /// The command lives as long as the pane.
    Background,
}

/// How long [`background`] waits for the multiplexer to reject a pane before returning.
const REJECT_WINDOW: Duration = Duration::from_millis(50);

/// Runs a command that returns once the pane exists, failing with its stderr if it does.
fn run(mut command: Command) -> Result<(), MultiplexerError> {
    let program = program(&command);
    let output = command
        .stdin(Stdio::null())
        .output()
        .map_err(|source| MultiplexerError::spawn(&program, source))?;
    if output.status.success() {
        return Ok(());
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    Err(MultiplexerError::failed(program, output.status, stderr.trim()))
}

/// Starts a command that lives as long as the pane, failing if it is rejected right away.
fn background(mut command: Command) -> Result<(), MultiplexerError> {
    let program = program(&command);
    let child = command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|source| MultiplexerError::spawn(&program, source))?;
    let (rejected, rejection) = mpsc::channel();
    let reaped = program.clone();
    std::thread::spawn(move || {
        let Some(error) = rejection_of(reaped, child) else { return };
        if let Err(mpsc::SendError(error)) = rejected.send(error) {
            tracing::warn!("{error}");
        }
    });
    match rejection.recv_timeout(REJECT_WINDOW) {
        Ok(error) => Err(error),
        Err(_) => Ok(()),
    }
}

fn rejection_of(program: String, child: Child) -> Option<MultiplexerError> {
    // The pane's program writes to the pane, so stderr holds only the multiplexer's errors.
    match child.wait_with_output() {
        Ok(output) if output.status.success() || output.stderr.is_empty() => None,
        Ok(output) => {
            let stderr = String::from_utf8_lossy(&output.stderr);
            Some(MultiplexerError::failed(program, output.status, stderr.trim()))
        }
        Err(source) => Some(MultiplexerError::spawn(program, source)),
    }
}

fn program(command: &Command) -> String {
    command.get_program().to_string_lossy().into_owned()
}

#[cfg(test)]
mod tests;
