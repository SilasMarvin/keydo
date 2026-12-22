use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::Component;
use std::path::Path;
use std::path::PathBuf;

pub fn expand_tilde(path: &Path) -> PathBuf {
    if path.starts_with("~")
        && let Some(dirs) = directories::BaseDirs::new()
    {
        let mut expanded = dirs.home_dir().to_owned();
        // Append the suffix verbatim. Joining a leading slash would discard the home directory.
        expanded.as_mut_os_string().push(OsStr::from_bytes(&path.as_os_str().as_bytes()[1..]));
        return expanded;
    }

    path.to_path_buf()
}

pub fn normalize(path: PathBuf) -> PathBuf {
    let mut normalized = PathBuf::new();

    for component in path.components() {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_first_tilde_component_expands() {
        let dirs = directories::BaseDirs::new().unwrap();
        let home = dirs.home_dir();
        assert_eq!(expand_tilde(Path::new("~")), home);
        assert_eq!(expand_tilde(Path::new("~//tmp/note")), home.join("tmp/note"));
        assert_eq!(expand_tilde(Path::new("~/~/note")), home.join("~/note"));
        for name in ["~user/note", "./~/note", "/tmp/~/note"] {
            assert_eq!(expand_tilde(Path::new(name)), Path::new(name));
        }
    }

    #[test]
    fn tilde_expansion_preserves_the_filename_and_directory_requirement() {
        let dirs = directories::BaseDirs::new().unwrap();
        let name = OsStr::from_bytes(b"~/\xff/.");
        let expected = dirs.home_dir().join(OsStr::from_bytes(b"\xff/."));
        assert_eq!(expand_tilde(Path::new(name)).as_os_str(), expected.as_os_str());
    }
}
