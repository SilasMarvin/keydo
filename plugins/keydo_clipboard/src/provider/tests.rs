use super::*;

#[test]
fn base64_matches_rfc4648_vectors() {
    // RFC 4648 section 10.
    assert_eq!(base64_encode(b""), "");
    assert_eq!(base64_encode(b"f"), "Zg==");
    assert_eq!(base64_encode(b"fo"), "Zm8=");
    assert_eq!(base64_encode(b"foo"), "Zm9v");
    assert_eq!(base64_encode(b"foob"), "Zm9vYg==");
    assert_eq!(base64_encode(b"fooba"), "Zm9vYmE=");
    assert_eq!(base64_encode(b"foobar"), "Zm9vYmFy");
}

#[test]
fn base64_encodes_non_ascii() {
    assert_eq!(base64_encode("é".as_bytes()), "w6k=");
    assert_eq!(base64_encode("日本".as_bytes()), "5pel5pys");
}

#[test]
fn osc52_targets_the_right_selection() {
    assert_eq!(osc52_sequence("foo", ClipboardTarget::System), "\x1b]52;c;Zm9v\x07");
    assert_eq!(osc52_sequence("foo", ClipboardTarget::Primary), "\x1b]52;p;Zm9v\x07");
}

#[test]
fn osc52_empty_content_clears_the_selection() {
    // Per the xterm spec a `Pd` that is not valid base64 clears the selection, and the empty
    // string qualifies. Clearing is the behaviour we want for an empty yank.
    assert_eq!(osc52_sequence("", ClipboardTarget::System), "\x1b]52;c;\x07");
}

#[test]
fn control_bytes_in_content_cannot_escape_the_sequence() {
    let sequence = osc52_sequence("\x1b]0;pwned\x07", ClipboardTarget::System);

    assert_eq!(sequence, "\x1b]52;c;G10wO3B3bmVkBw==\x07");
    assert_eq!(sequence.matches('\x1b').count(), 1);
    assert!(!sequence.contains("pwned"));
}

#[test]
fn none_provider_drops_writes_and_refuses_reads() {
    let provider = ClipboardProvider::None;
    assert_eq!(provider.write("hello", ClipboardTarget::System).unwrap(), WriteOutcome::Written);
    assert!(matches!(
        provider.read(ClipboardTarget::System),
        Err(ClipboardError::ReadingNotSupported { .. })
    ));
}

#[test]
fn termcode_delegates_writes_and_refuses_reads() {
    let provider = ClipboardProvider::Termcode;
    assert_eq!(
        provider.write("hello", ClipboardTarget::System).unwrap(),
        WriteOutcome::DelegateToTerminal
    );
    assert!(matches!(
        provider.read(ClipboardTarget::System),
        Err(ClipboardError::ReadingNotSupported { .. })
    ));
}

#[cfg(unix)]
fn custom(read: &'static [&'static str], write: &'static [&'static str]) -> ClipboardProvider {
    fn command(parts: &'static [&'static str]) -> ClipboardCommand {
        ClipboardCommand {
            command: Cow::Borrowed(parts[0]),
            args: parts[1..].iter().map(|arg| Cow::Borrowed(*arg)).collect(),
        }
    }
    ClipboardProvider::Custom(CommandProvider {
        read: command(read),
        write: command(write),
        read_primary: None,
        write_primary: None,
    })
}

#[cfg(unix)]
#[test]
fn custom_provider_round_trips_through_stdin_and_stdout() {
    let provider = custom(&["echo", "from-the-clipboard"], &["cat"]);

    assert_eq!(
        provider.write("to-the-clipboard", ClipboardTarget::System).unwrap(),
        WriteOutcome::Written
    );
    assert_eq!(provider.read(ClipboardTarget::System).unwrap(), "from-the-clipboard\n");
}

#[cfg(unix)]
#[test]
fn failing_command_reports_stderr() {
    let provider = custom(&["sh", "-c", "echo boom >&2; exit 1"], &["cat"]);

    let error = provider.read(ClipboardTarget::System).unwrap_err();
    let ClipboardError::CommandFailed { stderr, .. } = error else {
        panic!("expected CommandFailed, got {error:?}");
    };
    assert!(stderr.contains("boom"), "stderr was {stderr:?}");
}

#[cfg(unix)]
#[test]
fn output_larger_than_a_pipe_buffer_does_not_deadlock() {
    // The pipes are drained before waiting; waiting first would hang here.
    let provider = custom(&["sh", "-c", "yes keydo | head -c 200000"], &["cat"]);

    assert_eq!(provider.read(ClipboardTarget::System).unwrap().len(), 200_000);
}

#[cfg(unix)]
#[test]
fn a_hanging_command_times_out_rather_than_blocking_forever() {
    let timeout = Duration::from_millis(100);
    let command = ClipboardCommand {
        command: Cow::Borrowed("sleep"),
        args: Cow::Borrowed(&[Cow::Borrowed("60")]),
    };

    let start = Instant::now();
    let error = run(&command, None, true, timeout).unwrap_err();
    assert!(matches!(error, ClipboardError::TimedOut { .. }), "got {error:?}");
    assert!(start.elapsed() < timeout * 20, "took {:?}", start.elapsed());
}

#[cfg(unix)]
#[test]
fn primary_falls_back_to_the_cache_when_the_provider_has_no_equivalent() {
    assert_eq!(
        ClipboardProvider::Pasteboard.write("x", ClipboardTarget::Primary).unwrap(),
        WriteOutcome::Written
    );
    assert!(matches!(
        ClipboardProvider::Pasteboard.read(ClipboardTarget::Primary),
        Err(ClipboardError::ReadingNotSupported { .. })
    ));
}

#[test]
fn detect_never_falls_back_to_none() {
    // A machine with no clipboard tooling must still reach the user's terminal over OSC 52.
    assert_ne!(ClipboardProvider::detect(), ClipboardProvider::None);
}
