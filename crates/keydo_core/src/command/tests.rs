use std::env;
use std::sync::Arc;

use super::*;
use crate::buffer::core::Buffer;
use crate::buffer::core::BufferSource;
use crate::config::EditorConfig;
use crate::test::engine;
use crate::test::engine::NoopDispatchSink;
use crate::test::engine::RecordingMultiplexer;
use crate::test::engine::Stage;
use crate::test::engine::env_with_multiplexer;

#[test]
fn run_in_pane_asks_the_multiplexer_for_the_mode_and_script() {
    let multiplexer = Arc::new(RecordingMultiplexer::default());
    let env = env_with_multiplexer(EditorConfig::default(), multiplexer.clone());
    let buffer = Buffer::from_rope_with_source(
        BufferSource::Memory { name: "pane".into() },
        ropey::Rope::new(),
        None,
    );
    let stage = Stage::new(env, buffer, Arc::new(NoopDispatchSink));

    stage
        .read_only(|ctx| {
            let mut command = Command::new("yazi");
            command.arg("a b");
            command.run_in_pane(ctx, LaunchMode::Float)
        })
        .expect("pane opens");

    let panes = multiplexer.panes();
    assert_eq!(panes.len(), 1);
    assert_eq!(panes[0].mode, LaunchMode::Float);
    assert!(panes[0].script.ends_with("exec 'yazi' 'a b'"), "{}", panes[0].script);
    assert!(panes[0].script.contains("export KEYDO_WINDOW_ID="), "{}", panes[0].script);
}

#[test]
fn commands_without_a_file_start_in_keydos_working_directory() {
    engine::viewing(EditorConfig::default(), |ctx| {
        let mut command = Command::new("picker");
        command.add_keydo_context(ctx).unwrap();
        assert_eq!(command.get_current_dir(), Some(ctx.cwd()));
    });
}

#[test]
fn commands_prefer_the_file_directory_unless_the_caller_sets_one() {
    let dir = tempfile::tempdir().unwrap();
    let file = tempfile::NamedTempFile::new_in(dir.path()).unwrap();
    let path = file.path().canonicalize().unwrap();
    let buffer = Buffer::builder().from_file(path.clone()).build().unwrap();
    let stage =
        Stage::new(engine::env(EditorConfig::default()), buffer, Arc::new(NoopDispatchSink));
    stage.read_only(|ctx| {
        let mut command = Command::new("picker");
        command.add_keydo_context(ctx).unwrap();
        assert_eq!(command.get_current_dir(), path.parent());

        command.current_dir("override");
        command.add_keydo_context(ctx).unwrap();
        assert_eq!(command.get_current_dir(), Some(Path::new("override")));
    });
}

#[test]
fn command_to_script_basic_exec() {
    let mut command = Command::new("echo");
    command.arg("hello world");

    let script = command_to_script(&command).expect("script");
    let expected = format!("exec {} {}", shell_escape("echo"), shell_escape("hello world"));

    assert_eq!(script, expected);
}

#[test]
fn command_to_script_includes_env_and_unsets() {
    let mut command = Command::new("cmd");
    command.env("A", "1");
    command.env_remove("B");
    command.arg("arg");

    let script = command_to_script(&command).expect("script");
    let expected = [
        format!("unset {}", shell_escape("B")),
        format!("export A={}", shell_escape("1")),
        format!("exec {} {}", shell_escape("cmd"), shell_escape("arg")),
    ]
    .join("\n");

    assert_eq!(script, expected);
}

#[test]
fn command_to_script_includes_current_dir() {
    let mut command = Command::new("cmd");
    let dir = env::temp_dir();
    command.current_dir(&dir);

    let script = command_to_script(&command).expect("script");
    let dir_str = dir.to_str().expect("temp dir utf-8");
    let expected = format!("cd {}\nexec {}", shell_escape(dir_str), shell_escape("cmd"));

    assert_eq!(script, expected);
}
