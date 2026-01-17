use std::path::Component;
use std::path::Path;
use std::path::PathBuf;

pub fn expand_tilde(path: &Path) -> PathBuf {
    let path_str = path.to_string_lossy();
    if path_str == "~" || path_str.starts_with("~/") {
        if let Some(home) = directories::BaseDirs::new().map(|dirs| dirs.home_dir().to_path_buf()) {
            if path_str == "~" {
                return home;
            }
            let suffix = path_str.trim_start_matches("~/");
            return home.join(suffix);
        }
    }

    path.to_path_buf()
}

pub fn normalize(path: PathBuf) -> PathBuf {
    let mut components = path.components();
    let mut normalized = PathBuf::new();

    while let Some(component) = components.next() {
        match component {
            Component::Prefix(prefix) => normalized.push(prefix.as_os_str()),
            Component::RootDir => normalized.push(Component::RootDir.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                normalized.pop();
            }
            Component::Normal(part) => normalized.push(part),
        }
    }

    normalized
}
