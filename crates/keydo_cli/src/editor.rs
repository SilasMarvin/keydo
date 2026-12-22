//! Jobs `kdc` hands to the installed editor, the only program that knows its own languages.

use std::ffi::OsStr;
use std::io;
use std::process::Command;
use std::process::ExitStatus;

use snafu::ResultExt;
use snafu::Snafu;
use snafu::ensure;

/// The editor `kdc --install` puts on `PATH`.
pub const EDITOR: &str = "keydo_user_instance";

#[derive(Debug, Snafu)]
pub enum EditorError {
    #[snafu(display(
        "Cannot find {EDITOR}. Install your editor with `kdc --install --config <PATH>`, and check \
         that Cargo's bin directory is on your PATH"
    ))]
    NotInstalled,

    #[snafu(display("Failed to run {EDITOR}"))]
    Spawn { source: io::Error },

    #[snafu(display("{EDITOR} {job} failed with {status}"))]
    Failed { job: &'static str, status: ExitStatus },
}

pub fn fetch_grammars() -> Result<(), EditorError> {
    run(EDITOR.as_ref(), "--fetch-grammars")
}

pub fn build_grammars() -> Result<(), EditorError> {
    run(EDITOR.as_ref(), "--build-grammars")
}

pub fn health() -> Result<(), EditorError> {
    run(EDITOR.as_ref(), "--health")
}

fn run(editor: &OsStr, job: &'static str) -> Result<(), EditorError> {
    let status = match Command::new(editor).arg(job).status() {
        Err(err) if err.kind() == io::ErrorKind::NotFound => return NotInstalledSnafu.fail(),
        status => status.context(SpawnSnafu)?,
    };
    ensure!(status.success(), FailedSnafu { job, status });
    Ok(())
}
