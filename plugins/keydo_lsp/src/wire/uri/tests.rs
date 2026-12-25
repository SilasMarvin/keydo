use super::*;

#[test]
fn a_plain_path_is_left_alone() {
    assert_eq!(from_path(Path::new("/home/me/project")), "file:///home/me/project");
}

#[test]
fn a_space_is_encoded() {
    assert_eq!(from_path(Path::new("/my project")), "file:///my%20project");
}

#[test]
fn non_ascii_is_percent_encoded_per_byte() {
    assert_eq!(from_path(Path::new("/café")), "file:///caf%C3%A9");
}

#[test]
fn every_encoding_round_trips() {
    for path in ["/home/me/a.rs", "/my project/b.rs", "/café/ünïcode.rs", "/a+b/c%d.rs"] {
        assert_eq!(to_path(&from_path(Path::new(path))), Some(PathBuf::from(path)));
    }
}

#[test]
fn a_non_file_scheme_has_no_path() {
    assert_eq!(to_path("untitled:Untitled-1"), None);
    assert_eq!(to_path("jdt://contents/rt.jar"), None);
}

#[test]
fn a_windows_path_keeps_its_drive_letter_in_the_path() {
    let uri = from_path(Path::new(r"C:\src\a.rs"));

    assert_eq!(uri, "file:///C:/src/a.rs");
    assert!(uri.starts_with("file:///"), "three slashes: the authority is empty");
}

#[test]
fn a_colon_in_a_file_name_is_still_encoded() {
    let uri = from_path(Path::new("/tmp/od:d/a.rs"));

    assert_eq!(uri, "file:///tmp/od%3Ad/a.rs");
}

#[test]
fn a_windows_path_survives_the_round_trip() {
    let uri = from_path(Path::new(r"C:\src\a.rs"));

    assert_eq!(to_path(&uri), Some(PathBuf::from("C:/src/a.rs")));
}

#[test]
fn a_posix_path_keeps_its_root() {
    assert_eq!(to_path("file:///tmp/a.rs"), Some(PathBuf::from("/tmp/a.rs")));
    assert_eq!(to_path("file:///c/a.rs"), Some(PathBuf::from("/c/a.rs")));
}
