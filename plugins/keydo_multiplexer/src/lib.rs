//! [`Multiplexer`]s for zellij, tmux and Rex, and [`detect`] to pick the one keydo runs in.

use std::process::Command;
use std::process::Stdio;
use std::sync::Arc;

use keydo_core::command::LaunchMode;
use keydo_core::multiplexer::Multiplexer;
use keydo_core::multiplexer::MultiplexerError;
use keydo_core::multiplexer::PaneRequest;

/// The multiplexer the `kdc` that started the server runs in: zellij, then tmux, then Rex.
///
/// Outside all three this is zellij, so opening a pane fails with zellij's error.
pub fn detect() -> Arc<dyn Multiplexer> {
    match detected(|name| std::env::var_os(name).is_some()) {
        Detected::Zellij => Arc::new(Zellij),
        Detected::Tmux => Arc::new(Tmux),
        Detected::Rex => Arc::new(Rex),
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Detected {
    Zellij,
    Tmux,
    Rex,
}

fn detected(is_set: impl Fn(&str) -> bool) -> Detected {
    if is_set("ZELLIJ") {
        Detected::Zellij
    } else if is_set("TMUX") {
        Detected::Tmux
    } else if is_set("REX_BLOCK") {
        Detected::Rex
    } else {
        Detected::Zellij
    }
}

/// Opens floats with `zellij run -f` and new panes with `zellij run`.
#[derive(Debug, Clone, Copy, Default)]
pub struct Zellij;

impl Zellij {
    fn command(pane: &PaneRequest<'_>) -> Command {
        let mut command = Command::new("zellij");
        command.arg("run");
        if pane.mode == LaunchMode::Float {
            command.args(["-f", "--width", "90%", "--height", "90%", "--x", "5%", "--y", "5%"]);
        }
        command.args(["-c", "--name", "keydo", "--", "bash", "-c", pane.script]);
        command
    }
}

impl Multiplexer for Zellij {
    fn open_pane(&self, pane: &PaneRequest<'_>) -> Result<(), MultiplexerError> {
        run(Self::command(pane))
    }
}

/// Opens floats with `tmux display-popup` and new panes with `tmux split-window`.
#[derive(Debug, Clone, Copy, Default)]
pub struct Tmux;

impl Tmux {
    fn command(pane: &PaneRequest<'_>) -> Command {
        let mut command = Command::new("tmux");
        match pane.mode {
            LaunchMode::Float => command.args([
                "display-popup",
                "-E",
                "-w",
                "90%",
                "-h",
                "90%",
                &format!("bash -c {}", shell_quote(pane.script)),
            ]),
            LaunchMode::NewPane => command.args(["split-window", "bash", "-c", pane.script]),
        };
        command
    }
}

impl Multiplexer for Tmux {
    fn open_pane(&self, pane: &PaneRequest<'_>) -> Result<(), MultiplexerError> {
        match pane.mode {
            // `display-popup` returns only when the popup's program exits, with its status.
            LaunchMode::Float => spawn(Self::command(pane)),
            LaunchMode::NewPane => run(Self::command(pane)),
        }
    }
}

/// Opens floats as a floating layer over the calling block's window, and new panes with
/// `rex split`.
///
/// Both carry keydo's `PATH`, since Rex starts commands in a login shell whose `PATH` can be
/// narrower.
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
    fn command(pane: &PaneRequest<'_>) -> Command {
        let mut command = Command::new("rex");
        command.arg("--autostart=false");
        match pane.mode {
            LaunchMode::Float => {
                let args = serde_json::json!({ "script": pane.script }).to_string();
                command.args(["do", "-e", REX_FLOAT_LUA, "--args", &args])
            }
            LaunchMode::NewPane => {
                command.args(["split", "--env", "PATH", "--", "bash", "-c", pane.script])
            }
        };
        command
    }
}

impl Multiplexer for Rex {
    fn open_pane(&self, pane: &PaneRequest<'_>) -> Result<(), MultiplexerError> {
        run(Self::command(pane))
    }
}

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

/// Starts a command that lives as long as the pane, reaping it in the background.
fn spawn(mut command: Command) -> Result<(), MultiplexerError> {
    let program = program(&command);
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|source| MultiplexerError::spawn(program, source))?;
    std::thread::spawn(move || child.wait());
    Ok(())
}

fn program(command: &Command) -> String {
    command.get_program().to_string_lossy().into_owned()
}

/// Quotes `input` as one shell word.
fn shell_quote(input: &str) -> String {
    format!("'{}'", input.replace('\'', r"'\''"))
}

#[cfg(test)]
mod tests;
