use std::ffi::OsStr;
use std::ffi::OsString;
use std::path::PathBuf;
use std::process::Command;
use std::process::Output;

use snafu::Location;
use snafu::OptionExt;
use snafu::ResultExt;
use snafu::Snafu;

use crate::context::ExecutionContext;
use crate::multiplexer::CommandTemplateVars;

#[derive(Debug, Snafu)]
pub enum CommandError {
    #[snafu(display("{context} is not valid UTF-8: {input:?}"))]
    InvalidUtf8 {
        #[snafu(implicit)]
        location: Location,
        context: String,
        input: OsString,
    },

    #[snafu(transparent)]
    Multiplexer { source: crate::multiplexer::MultiplexerError },

    #[snafu(display("Failed to run multiplexer command"))]
    RunMultiplexer {
        #[snafu(implicit)]
        location: Location,
        source: std::io::Error,
    },

    #[snafu(display("A pane is launched from a window, and this handler ran for none"))]
    NoWindow {
        #[snafu(implicit)]
        location: Location,
    },
}

#[derive(Debug, Clone, Copy)]
pub enum LaunchMode {
    Float,
    NewPane,
}

// This would ideally live in keydo_stdx as a `Command` extension, but keydo_core depends on
// keydo_stdx (and `ExecutionContext` lives here), so placing it there would create a cycle.
pub trait CommandExt {
    /// Injects Keydo runtime context into the command's environment.
    ///
    /// This always overwrites `KEYDO_SERVER_ID`, `KEYDO_WINDOW_ID`, `KEYDO_ORIGIN_WINDOW_ID`,
    /// and `KEYDO_LOG_PATH`.
    /// If the active buffer has a file-backed path, `KEYDO_BUFFER_PATH` is set as well.
    ///
    /// If the command has no working directory configured, this sets it to the parent directory
    /// of the active buffer's path (when available).
    fn add_keydo_context<C: ExecutionContext + ?Sized>(
        &mut self,
        ctx: &mut C,
    ) -> Result<&mut Self, CommandError>;

    /// Adds `--server <id>` argument for spawning a kdc instance.
    fn add_server_arg<C: ExecutionContext + ?Sized>(&mut self, ctx: &mut C) -> &mut Self;

    /// Adds `--origin-window <id>` argument for spawning a kdc widget.
    fn add_origin_window_arg<C: ExecutionContext + ?Sized>(&mut self, ctx: &mut C) -> &mut Self;

    /// Launches the command via the configured multiplexer.
    ///
    /// The returned `Output` is from the multiplexer invocation, not the target process.
    /// It can be used to detect launch failures, but does not capture the target process output.
    fn run_in_pane<C: ExecutionContext + ?Sized>(
        self,
        ctx: &mut C,
        mode: LaunchMode,
    ) -> Result<Output, CommandError>;
}

impl CommandExt for Command {
    fn add_keydo_context<C: ExecutionContext + ?Sized>(
        &mut self,
        ctx: &mut C,
    ) -> Result<&mut Self, CommandError> {
        let server_id = ctx.server().id;
        let window_id = ctx.current_window_id().context(NoWindowSnafu)?;
        let origin_window_id = ctx.current_window().context(NoWindowSnafu)?.origin().window_id;
        let log_path = &ctx.server().logging.path;
        let log_path_str = os_to_string(log_path.as_os_str(), "KEYDO_LOG_PATH")?;

        self.env("KEYDO_SERVER_ID", server_id.to_string());
        self.env("KEYDO_WINDOW_ID", window_id.to_string());
        self.env("KEYDO_ORIGIN_WINDOW_ID", origin_window_id.to_string());
        self.env("KEYDO_LOG_PATH", log_path_str);

        if let Some(buffer_path) = active_buffer_path(ctx) {
            let buffer_path_str = os_to_string(buffer_path.as_os_str(), "Buffer path")?;
            self.env("KEYDO_BUFFER_PATH", buffer_path_str);

            if self.get_current_dir().is_none()
                && let Some(parent) = buffer_path.parent()
            {
                self.current_dir(parent);
            }
        }

        // TODO: Inject workspace roots + editor CWD once those are defined.

        Ok(self)
    }

    fn add_server_arg<C: ExecutionContext + ?Sized>(&mut self, ctx: &mut C) -> &mut Self {
        self.arg("--server").arg(ctx.server().id.to_string());
        self
    }

    fn add_origin_window_arg<C: ExecutionContext + ?Sized>(&mut self, ctx: &mut C) -> &mut Self {
        if let Some(window) = ctx.current_window() {
            let origin = window.origin().window_id;
            self.arg("--origin-window").arg(origin.to_string());
        }
        self
    }

    fn run_in_pane<C: ExecutionContext + ?Sized>(
        mut self,
        ctx: &mut C,
        mode: LaunchMode,
    ) -> Result<Output, CommandError> {
        self.add_keydo_context(ctx)?;
        let script = command_to_script(&self)?;
        let mux_vars = CommandTemplateVars { script: &script };
        let command = match mode {
            LaunchMode::Float => ctx.config().multiplexer.render_float(&mux_vars)?,
            LaunchMode::NewPane => ctx.config().multiplexer.render_new_window(&mux_vars)?,
        };

        let output = Command::new(command.program)
            .args(&command.args)
            .output()
            .context(RunMultiplexerSnafu)?;

        Ok(output)
    }
}

fn active_buffer_path<C: ExecutionContext + ?Sized>(ctx: &mut C) -> Option<PathBuf> {
    let buffer_id = ctx.current_window()?.active_buffer_id()?;
    let buffer_arc = ctx.buffers().get(buffer_id)?;
    let buffer = buffer_arc.read();
    match &buffer.source {
        crate::buffer::core::BufferSource::File { path, .. } => Some(path.clone()),
        crate::buffer::core::BufferSource::Memory { .. } => None,
    }
}

fn command_to_script(command: &Command) -> Result<String, CommandError> {
    let program = os_to_string(command.get_program(), "command program")?;
    let args = command
        .get_args()
        .map(|arg| os_to_string(arg, "command argument"))
        .collect::<Result<Vec<_>, CommandError>>()?;

    let current_dir = command
        .get_current_dir()
        .map(|dir| os_to_string(dir.as_os_str(), "command current_dir"))
        .transpose()?;

    let mut env_sets = Vec::new();
    let mut env_unsets = Vec::new();
    for (key, value) in command.get_envs() {
        let key = os_to_string(key, "environment key")?;
        match value {
            Some(value) => {
                let value = os_to_string(value, "environment value")?;
                env_sets.push((key, value));
            }
            None => env_unsets.push(key),
        }
    }

    let mut lines = Vec::new();
    if let Some(dir) = current_dir {
        lines.push(format!("cd {}", shell_escape(&dir)));
    }

    for key in env_unsets {
        lines.push(format!("unset {}", shell_escape(&key)));
    }
    for (key, value) in env_sets {
        lines.push(format!("export {key}={}", shell_escape(&value)));
    }
    let mut command_line = String::from("exec ");
    command_line.push_str(&shell_escape(&program));
    for arg in args {
        command_line.push(' ');
        command_line.push_str(&shell_escape(&arg));
    }
    lines.push(command_line);

    Ok(lines.join("\n"))
}

fn os_to_string(input: &OsStr, context: &str) -> Result<String, CommandError> {
    input
        .to_str()
        .map(|value| value.to_string())
        .context(InvalidUtf8Snafu { context: context.to_string(), input: input.to_os_string() })
}

fn shell_escape(input: &str) -> String {
    let mut escaped = String::from("'");
    for ch in input.chars() {
        if ch == '\'' {
            escaped.push_str("'\"'\"'");
        } else {
            escaped.push(ch);
        }
    }
    escaped.push('\'');
    escaped
}

#[cfg(test)]
mod tests {
    use std::env;

    use super::*;

    #[test]
    fn command_to_script_basic_exec() {
        let mut command = Command::new("echo");
        command.arg("hello world");

        let script = command_to_script(&command).expect("script");
        let expected = format!("exec {} {}", shell_escape("echo"), shell_escape("hello world"));

        assert_eq!(script, expected);
    }

    #[test]
    fn command_to_script_includes_env_and_unsets() {
        let mut command = Command::new("cmd");
        command.env("A", "1");
        command.env_remove("B");
        command.arg("arg");

        let script = command_to_script(&command).expect("script");
        let expected = [
            format!("unset {}", shell_escape("B")),
            format!("export A={}", shell_escape("1")),
            format!("exec {} {}", shell_escape("cmd"), shell_escape("arg")),
        ]
        .join("\n");

        assert_eq!(script, expected);
    }

    #[test]
    fn command_to_script_includes_current_dir() {
        let mut command = Command::new("cmd");
        let dir = env::temp_dir();
        command.current_dir(&dir);

        let script = command_to_script(&command).expect("script");
        let dir_str = dir.to_str().expect("temp dir utf-8");
        let expected = format!("cd {}\nexec {}", shell_escape(dir_str), shell_escape("cmd"));

        assert_eq!(script, expected);
    }
}
