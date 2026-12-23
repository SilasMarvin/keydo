use std::os::unix::process::ExitStatusExt;
use std::process::ExitStatus;

use super::ClientEnv;
use super::MultiplexerError;

#[test]
fn failed_shows_stderr() {
    let error = MultiplexerError::failed("rex", ExitStatus::from_raw(256), "no session");
    assert_eq!(error.to_string(), "rex failed (exit status: 1): no session");
}

#[test]
fn failed_without_stderr_ends_at_the_status() {
    let error = MultiplexerError::failed("rex", ExitStatus::from_raw(256), "");
    assert_eq!(error.to_string(), "rex failed (exit status: 1)");
}

#[test]
fn other_shows_its_source() {
    assert_eq!(MultiplexerError::other("no socket").to_string(), "no socket");
}

#[test]
fn a_client_env_keeps_its_values_out_of_debug() {
    let env = ClientEnv::from_iter([("API_TOKEN", "hunter2")]);
    assert_eq!(format!("{env:?}"), "ClientEnv(1 variables)");
}
