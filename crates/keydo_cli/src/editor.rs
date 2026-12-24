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
        "{EDITOR} is not installed. Install your editor with `kdc --install --config <PATH>`, and check \
         that Cargo's bin directory is on your PATH"
    ))]
    NotInstalled,

    #[snafu(display("Could not run {EDITOR}"))]
    Spawn { source: io::Error },

    #[snafu(display("Could not run {EDITOR} {job}, which {}", keydo_stdx::process::ended(*status)))]
    Failed { job: &'static str, status: ExitStatus },
}

/// Fetches the grammars of `languages`, or every grammar when there are none.
pub fn fetch_grammars(languages: &[String]) -> Result<(), EditorError> {
    run(EDITOR.as_ref(), "--fetch-grammars", languages)
}

/// Builds the grammars of `languages`, or every grammar when there are none.
pub fn build_grammars(languages: &[String]) -> Result<(), EditorError> {
    run(EDITOR.as_ref(), "--build-grammars", languages)
}

pub fn health() -> Result<(), EditorError> {
    run(EDITOR.as_ref(), "--health", &[])
}

fn run(editor: &OsStr, job: &'static str, args: &[String]) -> Result<(), EditorError> {
    let status = match Command::new(editor).arg(job).args(args).status() {
        Err(err) if err.kind() == io::ErrorKind::NotFound => return NotInstalledSnafu.fail(),
        status => status.context(SpawnSnafu)?,
    };
    ensure!(status.success(), FailedSnafu { job, status });
    Ok(())
}
