use std::io;
use std::path::Path;
use std::process::Command;
use std::process::Stdio;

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
    let output = Command::new("cargo")
        .arg("install")
        .arg("--path")
        .arg(path)
        // TODO: Evaluate building in a temp target dir so the user doesn't have to worry about
        // conifugring .gitignore in their doftfile dir
        // .arg("--target-dir")
        // .arg()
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
