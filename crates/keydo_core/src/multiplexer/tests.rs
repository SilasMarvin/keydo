use std::os::unix::process::ExitStatusExt;
use std::process::ExitStatus;

use keydo_types::ClientEnv;

use super::LaunchMode;
use super::MultiplexerError;
use super::PaneRequest;

#[test]
fn failed_shows_stderr() {
    let error = MultiplexerError::failed("rex", ExitStatus::from_raw(256), "no session");
    assert_eq!(error.to_string(), "rex exited with code 1: no session");
}

#[test]
fn failed_without_stderr_ends_at_the_status() {
    let error = MultiplexerError::failed("rex", ExitStatus::from_raw(256), "");
    assert_eq!(error.to_string(), "rex exited with code 1");
}

#[test]
fn other_shows_its_source() {
    let error = MultiplexerError::other("no socket");
    assert_eq!(keydo_stdx::error::with_causes(&error), "no socket");
}

#[test]
fn a_pane_command_sees_only_the_clients_environment() {
    let client_env = ClientEnv::from_iter([("REX_BLOCK", "block:1")]);
    let output = PaneRequest::new(LaunchMode::Float, "", &client_env)
        .command("/usr/bin/env")
        .output()
        .expect("env runs");
    assert_eq!(String::from_utf8_lossy(&output.stdout), "REX_BLOCK=block:1\n");
}
