use std::os::unix::process::ExitStatusExt;
use std::process::ExitStatus;

use super::ended;

#[test]
fn a_code_or_a_signal_is_named_once() {
    assert_eq!(ended(ExitStatus::from_raw(1 << 8)), "exited with code 1");
    assert_eq!(ended(ExitStatus::from_raw(9)), "was stopped by signal 9");
}
