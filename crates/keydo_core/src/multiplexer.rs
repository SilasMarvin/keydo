//! How keydo opens panes in its clients' terminal multiplexers.

use std::collections::BTreeMap;
use std::error::Error;
use std::ffi::OsStr;
use std::ffi::OsString;
use std::fmt;
use std::io;
use std::process::Command;
use std::process::ExitStatus;

use serde::Deserialize;
use serde::Serialize;
use snafu::Snafu;

/// Opens keydo panes in a terminal multiplexer.
///
/// [`open_pane`](Multiplexer::open_pane) runs on the server's event loop, so it must return once
/// the pane is requested and never wait for the pane's script to exit.
///
/// Start programs with [`PaneRequest::command`]. The server outlives the pane it was started from,
/// so its own environment can name one that has closed.
pub trait Multiplexer: Send + Sync + 'static {
    fn open_pane(&self, pane: PaneRequest<'_>) -> Result<(), MultiplexerError>;
}

/// Where a pane opens. A multiplexer without a mode's kind of pane opens a new pane instead.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum LaunchMode {
    Float,
    NewPane,
}

/// A pane for a [`Multiplexer`] to open.
#[derive(Debug, Clone, Copy)]
#[non_exhaustive]
pub struct PaneRequest<'a> {
    pub mode: LaunchMode,
    /// A bash script that changes directory, exports keydo's environment and `exec`s the program.
    pub script: &'a str,
    /// The environment of the client the pane opens for.
    pub client_env: &'a ClientEnv,
}

impl<'a> PaneRequest<'a> {
    pub fn new(mode: LaunchMode, script: &'a str, client_env: &'a ClientEnv) -> Self {
        Self { mode, script, client_env }
    }

    /// A command for `program`, found on the client's `PATH` and run with only the client's
    /// environment. Its `Debug` prints that environment, so keep it out of logs.
    pub fn command(&self, program: impl AsRef<OsStr>) -> Command {
        let mut command = Command::new(program);
        command.env_clear().envs(&self.client_env.0);
        command
    }
}

/// The environment variables a client was started with.
///
/// They can hold secrets, so `Debug` shows only how many there are.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClientEnv(BTreeMap<OsString, OsString>);

impl ClientEnv {
    pub fn get(&self, name: impl AsRef<OsStr>) -> Option<&OsStr> {
        self.0.get(name.as_ref()).map(OsString::as_os_str)
    }
}

impl<K: Into<OsString>, V: Into<OsString>> FromIterator<(K, V)> for ClientEnv {
    fn from_iter<I: IntoIterator<Item = (K, V)>>(vars: I) -> Self {
        Self(vars.into_iter().map(|(name, value)| (name.into(), value.into())).collect())
    }
}

impl fmt::Debug for ClientEnv {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ClientEnv({} vars)", self.0.len())
    }
}

#[derive(Debug, Snafu)]
#[non_exhaustive]
pub enum MultiplexerError {
    #[snafu(display("Could not start {program}"))]
    #[non_exhaustive]
    Spawn { program: String, source: io::Error },

    #[snafu(display("{program} {}{}", keydo_stdx::process::ended(*status), stderr_suffix(stderr)))]
    #[non_exhaustive]
    Failed { program: String, status: ExitStatus, stderr: String },

    #[snafu(transparent)]
    #[non_exhaustive]
    Other { source: Box<dyn Error + Send + Sync> },
}

impl MultiplexerError {
    pub fn spawn(program: impl Into<String>, source: io::Error) -> Self {
        Self::Spawn { program: program.into(), source }
    }

    pub fn failed(
        program: impl Into<String>,
        status: ExitStatus,
        stderr: impl Into<String>,
    ) -> Self {
        Self::Failed { program: program.into(), status, stderr: stderr.into() }
    }

    pub fn other(source: impl Into<Box<dyn Error + Send + Sync>>) -> Self {
        Self::Other { source: source.into() }
    }
}

fn stderr_suffix(stderr: &str) -> String {
    if stderr.is_empty() { String::new() } else { format!(": {stderr}") }
}

#[cfg(test)]
mod tests;
