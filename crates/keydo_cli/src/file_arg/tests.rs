use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;

use keydo_core::action::Action;
use keydo_core::action::ActionParams;
use keydo_core_actions::OpenFile;

use super::*;

fn file(path: &str, line: Option<usize>, column: Option<usize>) -> FileArg {
    FileArg { path: PathBuf::from(path), line, column }
}

#[test]
fn a_position_is_read_from_the_end_of_the_path() {
    for (input, expected) in [
        ("foo", file("foo", None, None)),
        ("foo:42", file("foo", Some(42), None)),
        ("foo:42:7", file("foo", Some(42), Some(7))),
        ("foo:0:0", file("foo", Some(1), Some(1))),
        ("foo:bar:42", file("foo:bar", Some(42), None)),
        ("foo:1:2:3", file("foo:1", Some(2), Some(3))),
        ("foo:42:", file("foo:42:", None, None)),
    ] {
        assert_eq!(input.parse(), Ok(expected), "{input}");
    }
}

/// `kdc` names the action and its flags as text, so this reads them back as the server does.
#[test]
fn the_open_command_reads_back_as_the_open_file_action() {
    for path in [
        "/a/plain.rs",
        "/a/with space.rs",
        "/a/it's \"quoted\".rs",
        "/a/$HOME `x` \\ # * ^.rs",
        "/a/two\nlines\r.rs",
        "/a/trailing ",
        "/a/né 日本.rs",
        "/a/b:12",
        "--help",
        "-x",
    ] {
        for (line, column) in [(None, None), (Some(3), None), (Some(3), Some(9))] {
            let command = file(path, line, column).open_command().expect("a command");

            let words = shlex::split(command.trim()).expect("balanced quotes");
            let (id, rest) = words.split_first().expect("an action");
            assert_eq!(id, OpenFile::ID);
            let args = <OpenFile as Action>::Params::parse(rest).expect("the action's arguments");
            assert_eq!(args.path, PathBuf::from(path));
            assert_eq!(args.position.map(|at| (at.line, at.column)), line.map(|at| (at, column)));
        }
    }
}

#[test]
fn a_path_that_cannot_be_sent_is_refused() {
    let not_utf8 = FileArg { path: OsStr::from_bytes(b"/a/\xff").into(), line: None, column: None };
    assert!(matches!(not_utf8.open_command(), Err(OpenCommandError::NotUtf8)));
    let nul = file("/a/\0", None, None);
    assert!(matches!(nul.open_command(), Err(OpenCommandError::Quote { .. })));
}
