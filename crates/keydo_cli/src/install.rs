use std::io;
use std::path::Path;
use std::process::Command;
use std::process::Stdio;

use keydo_core::paths;
use snafu::Location;
use snafu::ResultExt;
use snafu::Snafu;
use snafu::ensure;

#[derive(Debug, Snafu)]
pub enum InstallError {
    CargoInstallCommand {
        #[snafu(implicit)]
        location: Location,
        source: io::Error,
    },

    #[snafu(display("Error compiling and installing keydo configuration: {error}"))]
    CargoInstall {
        #[snafu(implicit)]
        location: Location,
        error: String,
    },
}

pub fn install(path: &Path) -> Result<(), InstallError> {
    let target_dir = paths::install_target_dir();
    let _ = std::fs::create_dir_all(&target_dir);
    let output = Command::new("cargo")
        .arg("install")
        .arg("--path")
        .arg(path)
        .arg("--target-dir")
        .arg(&target_dir)
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .output()
        .context(CargoInstallCommandSnafu)?;

    println!("status: {}", output.status);

    ensure!(
        output.status.success(),
        CargoInstallSnafu { error: String::from_utf8_lossy(&output.stderr) }
    );

    Ok(())
}
