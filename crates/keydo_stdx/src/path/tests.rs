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
