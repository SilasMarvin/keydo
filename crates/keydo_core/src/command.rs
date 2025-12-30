use std::ffi::OsStr;
use std::path::PathBuf;
use std::process::Command;
use std::process::Output;

use anyhow::Context as _;

use crate::context::ExecutionContext;
use crate::multiplexer::CommandTemplateVars;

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
    /// This always overwrites `KEYDO_SERVER_ID`, `KEYDO_WINDOW_ID`, and `KEYDO_LOG_PATH`.
    /// If the active buffer has a file-backed path, `KEYDO_BUFFER_PATH` is set as well.
    ///
    /// If the command has no working directory configured, this sets it to the parent directory
    /// of the active buffer's path (when available).
    fn add_keydo_context<C: ExecutionContext>(&mut self, ctx: &mut C) -> anyhow::Result<&mut Self>;

    /// Launches the command via the configured multiplexer.
    ///
    /// The returned `Output` is from the multiplexer invocation, not the target process.
    /// It can be used to detect launch failures, but does not capture the target process output.
    fn run_in_pane<C: ExecutionContext>(
        self,
        ctx: &mut C,
        mode: LaunchMode,
    ) -> anyhow::Result<Output>;
}

impl CommandExt for Command {
    fn add_keydo_context<C: ExecutionContext>(&mut self, ctx: &mut C) -> anyhow::Result<&mut Self> {
        let server_id = ctx.server_id();
        let window_id = ctx.window().window_id;
        let log_path = &ctx.server().logging.path;
        let log_path_str = log_path
            .to_str()
            .with_context(|| format!("KEYDO_LOG_PATH is not valid UTF-8: {:?}", log_path))?;

        self.env("KEYDO_SERVER_ID", server_id.to_string());
        self.env("KEYDO_WINDOW_ID", window_id.to_string());
        self.env("KEYDO_LOG_PATH", log_path_str);

        if let Some(buffer_path) = active_buffer_path(ctx) {
            let buffer_path_str = buffer_path
                .to_str()
                .with_context(|| format!("Buffer path is not valid UTF-8: {:?}", buffer_path))?;
            self.env("KEYDO_BUFFER_PATH", buffer_path_str);

            if self.get_current_dir().is_none() {
                if let Some(parent) = buffer_path.parent() {
                    self.current_dir(parent);
                }
            }
        }

        // TODO: Inject workspace roots + editor CWD once those are defined.

        Ok(self)
    }

    fn run_in_pane<C: ExecutionContext>(
        mut self,
        ctx: &mut C,
        mode: LaunchMode,
    ) -> anyhow::Result<Output> {
        self.add_keydo_context(ctx)?;

        let script = command_to_script(&self)?;
        let mux_vars = CommandTemplateVars { script: &script };
        let command = match mode {
            LaunchMode::Float => ctx.settings().multiplexer.render_float(&mux_vars)?,
            LaunchMode::NewPane => ctx.settings().multiplexer.render_new_window(&mux_vars)?,
        };

        let output = Command::new(command.program)
            .args(&command.args)
            .output()
            .with_context(|| "Failed to run multiplexer command")?;

        Ok(output)
    }
}

fn active_buffer_path<C: ExecutionContext>(ctx: &mut C) -> Option<PathBuf> {
    let buffer_id = ctx.window().active_buffer_id?;
    let buffer = ctx.buffers_mut().get(&buffer_id)?.read();
    buffer.url.to_file_path().ok()
}

fn command_to_script(command: &Command) -> anyhow::Result<String> {
    let program = os_to_string(command.get_program(), "command program")?;
    let args = command
        .get_args()
        .map(|arg| os_to_string(arg, "command argument"))
        .collect::<anyhow::Result<Vec<_>>>()?;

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

fn os_to_string(input: &OsStr, context: &str) -> anyhow::Result<String> {
    input
        .to_str()
        .map(|value| value.to_string())
        .with_context(|| format!("{context} is not valid UTF-8: {input:?}"))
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
