use std::os::unix::net::UnixListener;

use super::*;

#[test]
fn cleanup_leaves_regular_files_and_replacement_listeners_alone() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("server.sock");
    fs::write(&path, "keep").unwrap();
    assert!(remove_socket(&path, &fs::symlink_metadata(&path).unwrap()).is_err());
    assert_eq!(fs::read_to_string(&path).unwrap(), "keep");
    fs::remove_file(&path).unwrap();

    let _first = UnixListener::bind(&path).unwrap();
    let original = fs::symlink_metadata(&path).unwrap();
    fs::remove_file(&path).unwrap();
    let _second = UnixListener::bind(&path).unwrap();
    remove_socket(&path, &original).unwrap();
    let current = fs::symlink_metadata(&path).unwrap();
    remove_socket(&path, &current).unwrap();
    assert!(!path.exists());
}
