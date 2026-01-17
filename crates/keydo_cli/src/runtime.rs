use std::path::Path;

use snafu::Snafu;

#[derive(Debug, Snafu)]
pub enum RuntimeError {}

pub fn dirs() -> Result<(), RuntimeError> {
    for (index, dir) in keydo_loader::runtime_dirs().iter().enumerate() {
        let exists = if dir.exists() { "exists" } else { "missing" };
        println!("{:>2}. {} ({exists})", index + 1, display_dir(dir));
    }
    Ok(())
}

fn display_dir(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}
