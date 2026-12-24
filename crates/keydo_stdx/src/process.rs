use std::process::ExitStatus;

/// How a process ended, as a phrase to follow its name: "exited with code 1", or "was stopped by
/// signal 9" on Unix.
pub fn ended(status: ExitStatus) -> String {
    if let Some(code) = status.code() {
        return format!("exited with code {code}");
    }
    #[cfg(unix)]
    if let Some(signal) = std::os::unix::process::ExitStatusExt::signal(&status) {
        return format!("was stopped by signal {signal}");
    }
    format!("ended with {status}")
}

#[cfg(all(test, unix))]
mod tests {
    use std::os::unix::process::ExitStatusExt;
    use std::process::ExitStatus;

    use super::ended;

    #[test]
    fn a_code_or_a_signal_is_named_once() {
        assert_eq!(ended(ExitStatus::from_raw(1 << 8)), "exited with code 1");
        assert_eq!(ended(ExitStatus::from_raw(9)), "was stopped by signal 9");
    }
}
