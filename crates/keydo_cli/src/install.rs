use std::ffi::OsStr;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::path::PathBuf;
use std::process::Command;
use std::process::ExitStatus;
use std::process::Stdio;

use keydo_loader::config;
use snafu::Location;
use snafu::ResultExt;
use snafu::Snafu;
use snafu::ensure;

use crate::utils::expand_home;

#[derive(Debug, Snafu)]
pub enum InstallError {
    #[snafu(display("Could not expand ~ without a home directory"))]
    NoHomeDir,

    #[snafu(display("Could not resolve {}", path.display()))]
    ResolvePath {
        path: PathBuf,
        #[snafu(implicit)]
        location: Location,
        source: io::Error,
    },

    #[snafu(display("Could not run cargo {command}"))]
    CargoCommand { command: &'static str, source: io::Error },

    #[snafu(display("Could not run cargo {command}, which {}", keydo_stdx::process::ended(*status)))]
    Cargo { command: &'static str, status: ExitStatus },
}

pub fn install(path: &Path) -> Result<(), InstallError> {
    let path =
        expand_home(path, std::env::var_os("HOME").as_deref()).ok_or(InstallError::NoHomeDir)?;
    let path = std::path::absolute(&path).context(ResolvePathSnafu { path })?;
    // cargo install --locked can accept a stale workspace lockfile or skip a missing one.
    if workspace_lockfile(&path)?.is_file() {
        cargo(&path, "fetch", &["--locked", "--target", "host-tuple"])?;
    } else {
        cargo(&path, "fetch", &["--target", "host-tuple"])?;
    }
    cargo(&path, "install", &["--locked", "--path", "."])
}

fn workspace_lockfile(path: &Path) -> Result<PathBuf, InstallError> {
    let command = "locate-project";
    let output = Command::new("cargo")
        .current_dir(path)
        .args([command, "--workspace", "--message-format", "plain"])
        .stderr(Stdio::inherit())
        .output()
        .context(CargoCommandSnafu { command })?;
    ensure!(output.status.success(), CargoSnafu { command, status: output.status });
    let manifest = output.stdout.strip_suffix(b"\n").unwrap_or(&output.stdout);
    Ok(Path::new(OsStr::from_bytes(manifest)).with_file_name("Cargo.lock"))
}

fn cargo(path: &Path, command: &'static str, args: &[&str]) -> Result<(), InstallError> {
    let status = Command::new("cargo")
        .current_dir(path)
        .env("CARGO_TARGET_DIR", config::install_target_dir())
        .arg(command)
        .args(args)
        .status()
        .context(CargoCommandSnafu { command })?;
    ensure!(status.success(), CargoSnafu { command, status });
    Ok(())
}
