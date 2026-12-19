//! How keydo opens panes in the terminal multiplexer it runs in.
//!
//! Core only defines the seam: [`Multiplexer`] opens a pane for a [`PaneRequest`]. The
//! implementations for specific multiplexers live outside core, in `keydo_multiplexer`, and a
//! config passes one to [`GlobalConfig::new`](crate::config::GlobalConfig::new).

use std::io;
use std::process::ExitStatus;

use snafu::Snafu;

use crate::command::LaunchMode;

/// Opens keydo panes in a terminal multiplexer.
///
/// [`open_pane`](Multiplexer::open_pane) runs on the server's event loop, so it must return once
/// the pane is requested and never wait for the pane's script to exit.
pub trait Multiplexer: Send + Sync + 'static {
    fn open_pane(&self, pane: &PaneRequest<'_>) -> Result<(), MultiplexerError>;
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

    #[snafu(display("{program} failed ({status}): {stderr}"))]
    #[non_exhaustive]
    Failed { program: String, status: ExitStatus, stderr: String },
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
}
