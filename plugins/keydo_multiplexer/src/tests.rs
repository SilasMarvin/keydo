use std::ffi::OsStr;
use std::fs;
use std::process::Command;
use std::sync::LazyLock;
use std::time::Duration;
use std::time::Instant;

use keydo_core::multiplexer::ClientEnv;
use keydo_core::multiplexer::LaunchMode;
use keydo_core::multiplexer::MultiplexerError;
use keydo_core::multiplexer::PaneRequest;
use keydo_stdx::error::with_causes;

use super::Launch;
use super::REX_FLOAT_LUA;
use super::Rex;
use super::Supported;
use super::Tmux;
use super::Zellij;
use super::background;
use super::detect;
use super::run;

const SCRIPT: &str = "cd '/tmp/a\\b'\nexec 'yazi'";

fn argv(command: &Command) -> Vec<String> {
    std::iter::once(command.get_program())
        .chain(command.get_args())
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect()
}

static NO_ENV: LazyLock<ClientEnv> = LazyLock::new(ClientEnv::default);

fn float() -> PaneRequest<'static> {
    PaneRequest::new(LaunchMode::Float, SCRIPT, &NO_ENV)
}

fn new_pane() -> PaneRequest<'static> {
    PaneRequest::new(LaunchMode::NewPane, SCRIPT, &NO_ENV)
}

fn sh(script: &str) -> Command {
    let mut command = Command::new("sh");
    command.args(["-c", script]);
    command
}

#[test]
fn zellij_float() {
    assert_eq!(
        argv(&Zellij::command(float())),
        [
            "zellij", "run", "-f", "--width", "90%", "--height", "90%", "--x", "5%", "--y", "5%",
            "-c", "--name", "keydo", "--", "bash", "-c", SCRIPT,
        ]
    );
}

#[test]
fn zellij_new_pane() {
    assert_eq!(
        argv(&Zellij::command(new_pane())),
        ["zellij", "run", "-c", "--name", "keydo", "--", "bash", "-c", SCRIPT]
    );
}

#[test]
fn tmux_float() {
    assert_eq!(
        argv(&Tmux::command(float())),
        ["tmux", "display-popup", "-E", "-w", "90%", "-h", "90%", "bash", "-c", SCRIPT]
    );
}

#[test]
fn tmux_new_pane() {
    assert_eq!(argv(&Tmux::command(new_pane())), ["tmux", "split-window", "bash", "-c", SCRIPT]);
}

#[test]
fn tmux_waits_only_for_new_panes() {
    assert_eq!(Tmux::launch(LaunchMode::Float), Launch::Background);
    assert_eq!(Tmux::launch(LaunchMode::NewPane), Launch::Wait);
}

#[test]
fn rex_float_passes_the_script_as_an_argument() {
    let args = argv(&Rex::command(float()));
    assert_eq!(args[..5], ["rex", "--autostart=false", "do", "-e", REX_FLOAT_LUA]);
    assert_eq!(args[5], "--args");
    let parsed: serde_json::Value = serde_json::from_str(&args[6]).expect("json args");
    assert_eq!(parsed, serde_json::json!({ "script": SCRIPT }));
    assert_eq!(args.len(), 7);
}

#[test]
fn rex_new_pane() {
    assert_eq!(
        argv(&Rex::command(new_pane())),
        ["rex", "--autostart=false", "split", "--env", "PATH", "--", "bash", "-c", SCRIPT]
    );
}

#[test]
fn launchers_run_in_the_clients_environment() {
    let client_env = ClientEnv::from_iter([("PATH", "/client/bin"), ("REX_BLOCK", "block:1")]);
    let pane = PaneRequest::new(LaunchMode::Float, SCRIPT, &client_env);
    for command in [Zellij::command(pane), Tmux::command(pane), Rex::command(pane)] {
        let envs: Vec<_> = command.get_envs().collect();
        assert_eq!(
            envs,
            [
                (OsStr::new("PATH"), Some(OsStr::new("/client/bin"))),
                (OsStr::new("REX_BLOCK"), Some(OsStr::new("block:1"))),
            ],
            "{command:?}"
        );
    }
}

#[test]
fn detection_order() {
    let only = |set: &[&str]| Supported::in_env(&set.iter().map(|name| (*name, "1")).collect());
    assert_eq!(only(&["ZELLIJ", "TMUX", "REX_BLOCK"]), Some(Supported::Zellij));
    assert_eq!(only(&["TMUX", "REX_BLOCK"]), Some(Supported::Tmux));
    assert_eq!(only(&["REX_BLOCK"]), Some(Supported::Rex));
    assert_eq!(only(&[]), None);
}

#[test]
fn detect_opens_each_pane_in_its_clients_multiplexer() {
    let dir = tempfile::tempdir().expect("tempdir");
    let opened = dir.path().join("opened");
    // A shell writes the programs: held open for writing here, a concurrent test's fork could
    // inherit one and running it would fail with "Text file busy".
    let written = sh(r##"for program in zellij tmux rex; do
        printf '#!/bin/sh\necho %s >> "$OPENED"\n' "$program" > "$program" && chmod +x "$program"
    done"##)
    .current_dir(dir.path())
    .status()
    .expect("sh runs");
    assert!(written.success());

    let multiplexer = detect();
    for variable in ["REX_BLOCK", "ZELLIJ", "TMUX"] {
        let client_env = ClientEnv::from_iter([
            ("PATH", dir.path().as_os_str()),
            ("OPENED", opened.as_os_str()),
            (variable, OsStr::new("1")),
        ]);
        let pane = PaneRequest::new(LaunchMode::NewPane, SCRIPT, &client_env);
        multiplexer.open_pane(pane).expect("pane opens");
    }

    assert_eq!(fs::read_to_string(&opened).expect("panes opened"), "rex\nzellij\ntmux\n");
}

#[test]
fn a_client_in_no_multiplexer_is_told_the_supported_ones() {
    let error = detect().open_pane(float()).expect_err("no multiplexer");
    assert_eq!(with_causes(&error), "keydo opens panes only inside zellij, tmux or Rex");
}

#[test]
fn run_reports_a_missing_program() {
    let error = run(Command::new("keydo-no-such-multiplexer")).expect_err("missing program");
    let MultiplexerError::Spawn { ref source, .. } = error else { panic!("{error:?}") };
    let expected = format!("Could not start keydo-no-such-multiplexer: {source}");
    assert_eq!(with_causes(&error), expected);
}

#[test]
fn run_reports_failure_with_stderr() {
    let error = run(sh("echo 'no session' >&2; exit 2")).expect_err("non-zero exit");
    assert_eq!(error.to_string(), "sh exited with code 2: no session");
}

#[test]
fn run_accepts_success() {
    run(Command::new("true")).expect("success");
}

#[test]
fn background_returns_while_the_pane_lives() {
    let start = Instant::now();
    background(sh("sleep 5")).expect("pane opens");
    assert!(start.elapsed() < Duration::from_secs(1), "{:?}", start.elapsed());
}

#[test]
fn background_reports_an_immediate_rejection() {
    let error = background(sh("echo 'no current client' >&2; exit 1")).expect_err("rejected");
    assert_eq!(error.to_string(), "sh exited with code 1: no current client");
}

#[test]
fn background_ignores_the_panes_own_failure() {
    background(sh("exit 3")).expect("a pane whose program fails still opened");
}
