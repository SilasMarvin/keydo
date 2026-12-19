use std::process::Command;

use keydo_core::command::LaunchMode;
use keydo_core::multiplexer::MultiplexerError;
use keydo_core::multiplexer::PaneRequest;

use super::Detected;
use super::REX_FLOAT_LUA;
use super::Rex;
use super::Tmux;
use super::Zellij;
use super::detected;
use super::run;
use super::shell_quote;

const SCRIPT: &str = "cd '/tmp/a b'\nexec 'yazi'";

fn argv(command: &Command) -> Vec<String> {
    std::iter::once(command.get_program())
        .chain(command.get_args())
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect()
}

fn float() -> PaneRequest<'static> {
    PaneRequest::new(LaunchMode::Float, SCRIPT)
}

fn new_pane() -> PaneRequest<'static> {
    PaneRequest::new(LaunchMode::NewPane, SCRIPT)
}

#[test]
fn zellij_float() {
    assert_eq!(
        argv(&Zellij::command(&float())),
        [
            "zellij", "run", "-f", "--width", "90%", "--height", "90%", "--x", "5%", "--y", "5%",
            "-c", "--name", "keydo", "--", "bash", "-c", SCRIPT,
        ]
    );
}

#[test]
fn zellij_new_pane() {
    assert_eq!(
        argv(&Zellij::command(&new_pane())),
        ["zellij", "run", "-c", "--name", "keydo", "--", "bash", "-c", SCRIPT]
    );
}

#[test]
fn tmux_float_passes_one_shell_command() {
    let expected = format!("bash -c {}", shell_quote(SCRIPT));
    assert_eq!(
        argv(&Tmux::command(&float())),
        ["tmux", "display-popup", "-E", "-w", "90%", "-h", "90%", expected.as_str()]
    );
}

#[test]
fn tmux_new_pane() {
    assert_eq!(argv(&Tmux::command(&new_pane())), ["tmux", "split-window", "bash", "-c", SCRIPT]);
}

#[test]
fn rex_float_passes_the_script_as_an_argument() {
    let args = argv(&Rex::command(&float()));
    assert_eq!(args[..5], ["rex", "--autostart=false", "do", "-e", REX_FLOAT_LUA]);
    assert_eq!(args[5], "--args");
    let parsed: serde_json::Value = serde_json::from_str(&args[6]).expect("json args");
    assert_eq!(parsed, serde_json::json!({ "script": SCRIPT }));
    assert_eq!(args.len(), 7);
}

#[test]
fn rex_new_pane() {
    assert_eq!(
        argv(&Rex::command(&new_pane())),
        ["rex", "--autostart=false", "split", "--env", "PATH", "--", "bash", "-c", SCRIPT]
    );
}

#[test]
fn shell_quote_round_trips_through_sh() {
    let input = "it's $HOME \"quoted\"\nnext";
    let output = Command::new("sh")
        .args(["-c", &format!("printf %s {}", shell_quote(input))])
        .output()
        .expect("sh");
    assert_eq!(String::from_utf8(output.stdout).expect("utf8"), input);
}

#[test]
fn detection_order() {
    let only = |set: &'static [&'static str]| detected(move |name| set.contains(&name));
    assert_eq!(only(&["ZELLIJ", "TMUX", "REX_BLOCK"]), Detected::Zellij);
    assert_eq!(only(&["TMUX", "REX_BLOCK"]), Detected::Tmux);
    assert_eq!(only(&["REX_BLOCK"]), Detected::Rex);
    assert_eq!(only(&[]), Detected::Zellij);
}

#[test]
fn run_reports_a_missing_program() {
    let error = run(Command::new("keydo-no-such-multiplexer")).expect_err("missing program");
    assert!(matches!(error, MultiplexerError::Spawn { .. }), "{error:?}");
}

#[test]
fn run_reports_failure_with_stderr() {
    let mut command = Command::new("sh");
    command.args(["-c", "echo 'no session' >&2; exit 2"]);
    let error = run(command).expect_err("non-zero exit");
    assert_eq!(error.to_string(), "sh failed (exit status: 2): no session");
}

#[test]
fn run_accepts_success() {
    run(Command::new("true")).expect("success");
}
