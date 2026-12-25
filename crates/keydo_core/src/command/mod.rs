use std::ffi::OsStr;
use std::ffi::OsString;
use std::path::Path;
use std::path::PathBuf;
use std::process::Command;

use snafu::Location;
use snafu::OptionExt;
use snafu::Snafu;

use crate::context::Ctx;
use crate::context::CtxScope;
use crate::context::InWindow;
use crate::multiplexer::LaunchMode;
use crate::multiplexer::MultiplexerError;
use crate::multiplexer::PaneRequest;

#[derive(Debug, Snafu)]
#[non_exhaustive]
pub enum CommandError {
    #[snafu(display("{context} is not valid UTF-8: {input:?}"))]
    #[non_exhaustive]
    InvalidUtf8 {
        #[snafu(implicit)]
        location: Location,
        context: String,
        input: OsString,
    },

    #[snafu(transparent)]
    #[non_exhaustive]
    Multiplexer { source: MultiplexerError },
}

mod sealed {
    pub trait Sealed {}
}

impl sealed::Sealed for Command {}

pub trait CommandExt: sealed::Sealed {
    /// Injects Keydo runtime context into the command's environment.
    ///
    /// This always overwrites `KEYDO_SERVER_ID`, `KEYDO_WINDOW_ID`, `KEYDO_ORIGIN_WINDOW_ID`,
    /// and `KEYDO_LOG_PATH`.
    /// If the active buffer has a file-backed path, `KEYDO_BUFFER_PATH` is set as well.
    ///
    /// Keeps an explicit working directory, otherwise uses the active file's directory or
    /// [`Ctx::cwd`] when the window has no file.
    fn add_keydo_context(&mut self, ctx: Ctx<'_, InWindow>) -> Result<&mut Self, CommandError>;

    /// Adds `--server <id>` argument for spawning a kdc instance.
    fn add_server_arg<S: CtxScope>(&mut self, ctx: Ctx<'_, S>) -> &mut Self;

    /// Adds `--origin-window <id>` argument for spawning a kdc widget.
    fn add_origin_window_arg(&mut self, ctx: Ctx<'_, InWindow>) -> &mut Self;

    /// Opens a pane running the command through the configured multiplexer.
    ///
    /// The pane opens from the origin window's client while that window is open, so a split a
    /// picker asks for does not land in the picker's own float.
    ///
    /// Returns once the pane is requested; the command's own exit is not reported.
    fn run_in_pane(self, ctx: Ctx<'_, InWindow>, mode: LaunchMode) -> Result<(), CommandError>;
}

impl CommandExt for Command {
    fn add_keydo_context(&mut self, ctx: Ctx<'_, InWindow>) -> Result<&mut Self, CommandError> {
        let server_id = ctx.server().id;
        let window_id = ctx.window_id();
        let origin_window_id = ctx.origin().window_id;
        let log_path = &ctx.server().logging.path;
        let log_path_str = os_to_string(log_path.as_os_str(), "KEYDO_LOG_PATH")?;

        self.env("KEYDO_SERVER_ID", server_id.to_string());
        self.env("KEYDO_WINDOW_ID", window_id.to_string());
        self.env("KEYDO_ORIGIN_WINDOW_ID", origin_window_id.to_string());
        self.env("KEYDO_LOG_PATH", log_path_str);

        let buffer_path = active_buffer_path(ctx);
        if let Some(path) = &buffer_path {
            self.env("KEYDO_BUFFER_PATH", os_to_string(path.as_os_str(), "Buffer path")?);
        }
        if self.get_current_dir().is_none() {
            self.current_dir(buffer_path.as_deref().and_then(Path::parent).unwrap_or(ctx.cwd()));
        }

        Ok(self)
    }

    fn add_server_arg<S: CtxScope>(&mut self, ctx: Ctx<'_, S>) -> &mut Self {
        self.arg("--server").arg(ctx.server().id.to_string());
        self
    }

    fn add_origin_window_arg(&mut self, ctx: Ctx<'_, InWindow>) -> &mut Self {
        self.arg("--origin-window").arg(ctx.origin().window_id.to_string());
        self
    }

    fn run_in_pane(mut self, ctx: Ctx<'_, InWindow>, mode: LaunchMode) -> Result<(), CommandError> {
        self.add_keydo_context(ctx)?;
        let script = command_to_script(&self)?;
        ctx.config().multiplexer.open_pane(PaneRequest::new(
            mode,
            &script,
            ctx.origin_client_env(),
        ))?;
        Ok(())
    }
}

fn active_buffer_path(ctx: Ctx<'_, InWindow>) -> Option<PathBuf> {
    let buffer_id = ctx.active_buffer_id()?;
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
mod tests;
