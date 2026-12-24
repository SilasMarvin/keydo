//! [`Multiplexer`]s for zellij, tmux and Rex, and [`detect`] to pick the one each client runs in.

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
use keydo_stdx::error::with_causes;

/// Opens each pane in the multiplexer of the client it is for, looking for zellij, then tmux, then
/// Rex.
///
/// Outside all three, opening a pane fails with an error naming them.
pub fn detect() -> Arc<dyn Multiplexer> {
    Arc::new(Detect)
}

struct Detect;

impl Multiplexer for Detect {
    fn open_pane(&self, pane: PaneRequest<'_>) -> Result<(), MultiplexerError> {
        match Supported::in_env(pane.client_env) {
            Some(Supported::Zellij) => Zellij.open_pane(pane),
            Some(Supported::Tmux) => Tmux.open_pane(pane),
            Some(Supported::Rex) => Rex.open_pane(pane),
            None => {
                Err(MultiplexerError::other("keydo opens panes only inside zellij, tmux or Rex"))
            }
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Supported {
    Zellij,
    Tmux,
    Rex,
}

impl Supported {
    fn in_env(client_env: &ClientEnv) -> Option<Self> {
        if client_env.get("ZELLIJ").is_some() {
            Some(Self::Zellij)
        } else if client_env.get("TMUX").is_some() {
            Some(Self::Tmux)
        } else if client_env.get("REX_BLOCK").is_some() {
            Some(Self::Rex)
        } else {
            None
        }
    }
}

/// Opens floats with `zellij run -f` and new panes with `zellij run`.
#[derive(Debug, Clone, Copy, Default)]
pub struct Zellij;

impl Zellij {
    fn command(pane: PaneRequest<'_>) -> Command {
        let mut command = pane.command("zellij");
        command.arg("run");
        if pane.mode == LaunchMode::Float {
            command.args(["-f", "--width", "90%", "--height", "90%", "--x", "5%", "--y", "5%"]);
        }
        command.args(["-c", "--name", "keydo", "--", "bash", "-c", pane.script]);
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
        let mut command = pane.command("tmux");
        if pane.mode == LaunchMode::Float {
            command.args(["display-popup", "-E", "-w", "90%", "-h", "90%"]);
        } else {
            command.arg("split-window");
        }
        command.args(["bash", "-c", pane.script]);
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

/// Opens floats as a floating layer and new panes with `rex split`, both with the client's `PATH`.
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
        let mut command = pane.command("rex");
        command.arg("--autostart=false");
        if pane.mode == LaunchMode::Float {
            let args = serde_json::json!({ "script": pane.script }).to_string();
            command.args(["do", "-e", REX_FLOAT_LUA, "--args", &args]);
        } else {
            command.args(["split", "--env", "PATH", "--", "bash", "-c", pane.script]);
        }
        command
    }
}

impl Multiplexer for Rex {
    fn open_pane(&self, pane: PaneRequest<'_>) -> Result<(), MultiplexerError> {
        run(Self::command(pane))
    }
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
            tracing::warn!("{}", with_causes(&error));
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
