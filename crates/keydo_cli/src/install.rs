use std::fs;
use std::io;
use std::path::Path;
use std::path::PathBuf;
use std::process::Command;
use std::process::Stdio;

use keydo_loader::config;
use snafu::Location;
use snafu::ResultExt;
use snafu::Snafu;
use snafu::ensure;

/// Curated runtime assets that ship with the keydo source and must be copied to a
/// searched runtime dir for the installed binary to find them. Grammars are not
/// listed here: they are built per-machine into the cache runtime dir by
/// `kdc --grammar --build`.
const RUNTIME_ASSETS: [&str; 2] = ["queries", "themes"];

#[derive(Debug, Snafu)]
pub enum InstallError {
    #[snafu(display("Cannot resolve {}", path.display()))]
    ResolvePath {
        path: PathBuf,
        #[snafu(implicit)]
        location: Location,
        source: io::Error,
    },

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

    #[snafu(display("Failed to copy runtime asset from {} to {}", from.display(), to.display()))]
    CopyRuntime {
        from: PathBuf,
        to: PathBuf,
        #[snafu(implicit)]
        location: Location,
        source: io::Error,
    },
}

pub fn install(path: &Path) -> Result<(), InstallError> {
    let path = std::path::absolute(path).context(ResolvePathSnafu { path })?;
    let target_dir = config::install_target_dir();
    let _ = std::fs::create_dir_all(&target_dir);
    // Run from the editor so its toolchain, not the caller's directory's, builds it.
    let output = Command::new("cargo")
        .current_dir(&path)
        .arg("install")
        .arg("--path")
        .arg(&path)
        .arg("--target-dir")
        .arg(&target_dir)
        // TODO: Locked and offline configurable parameters that can be passed
        .arg("--locked")
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .output()
        .context(CargoInstallCommandSnafu)?;

    println!("status: {}", output.status);

    ensure!(
        output.status.success(),
        CargoInstallSnafu { error: String::from_utf8_lossy(&output.stderr) }
    );

    install_runtime_assets()?;

    Ok(())
}

/// Copy the curated runtime assets (queries, themes) from the keydo source tree
/// this binary was built from into the durable user runtime dir, which the
/// installed binary searches. Without this, an installed `kdc` finds no highlight
/// queries and opens files unhighlighted.
fn install_runtime_assets() -> Result<(), InstallError> {
    let Some(source) = keydo_loader::SOURCE_RUNTIME_DIR else {
        println!(
            "warning: this binary has no baked-in source runtime path; skipping runtime asset \
             install. Set KEYDO_RUNTIME to a directory containing queries/ and themes/."
        );
        return Ok(());
    };

    let source = Path::new(source);
    let dest_root = config::user_runtime_dir();

    for asset in RUNTIME_ASSETS {
        let from = source.join(asset);
        if !from.exists() {
            continue;
        }
        let to = dest_root.join(asset);
        copy_dir_all(&from, &to)
            .context(CopyRuntimeSnafu { from: from.clone(), to: to.clone() })?;
        println!("installed {asset} -> {}", to.display());
    }

    Ok(())
}

/// Recursively copy `from` into `to`, creating directories as needed and
/// overwriting existing files (so reinstalling picks up updated assets).
fn copy_dir_all(from: &Path, to: &Path) -> io::Result<()> {
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let entry_path = entry.path();
        let dest_path = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir_all(&entry_path, &dest_path)?;
        } else {
            fs::copy(&entry_path, &dest_path)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copy_dir_all_copies_nested_tree_and_overwrites() {
        let base = std::env::temp_dir().join("keydo_copy_dir_all_test");
        let _ = fs::remove_dir_all(&base);
        let src = base.join("src");
        let dst = base.join("dst");

        // Nested source: src/highlights.scm and src/rust/highlights.scm
        fs::create_dir_all(src.join("rust")).unwrap();
        fs::write(src.join("highlights.scm"), b"top").unwrap();
        fs::write(src.join("rust").join("highlights.scm"), b"new").unwrap();

        // Pre-existing stale file at the destination must be overwritten.
        fs::create_dir_all(dst.join("rust")).unwrap();
        fs::write(dst.join("rust").join("highlights.scm"), b"stale").unwrap();

        copy_dir_all(&src, &dst).unwrap();

        assert_eq!(fs::read_to_string(dst.join("highlights.scm")).unwrap(), "top");
        assert_eq!(fs::read_to_string(dst.join("rust").join("highlights.scm")).unwrap(), "new");

        let _ = fs::remove_dir_all(&base);
    }
}
