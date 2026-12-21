//! How keydo opens panes in the terminal multiplexer it runs in.

use std::error::Error;
use std::io;
use std::process::ExitStatus;

use snafu::Snafu;

/// Opens keydo panes in a terminal multiplexer.
///
/// [`open_pane`](Multiplexer::open_pane) runs on the server's event loop, so it must return once
/// the pane is requested and never wait for the pane's script to exit.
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
}

impl<'a> PaneRequest<'a> {
    pub fn new(mode: LaunchMode, script: &'a str) -> Self {
        Self { mode, script }
    }
}

#[derive(Debug, Snafu)]
#[non_exhaustive]
pub enum MultiplexerError {
    #[snafu(display("Failed to start {program}"))]
    #[non_exhaustive]
    Spawn { program: String, source: io::Error },

    #[snafu(display("{program} failed ({status}){}", stderr_suffix(stderr)))]
    #[non_exhaustive]
    Failed { program: String, status: ExitStatus, stderr: String },

    #[snafu(display("{source}"))]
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
