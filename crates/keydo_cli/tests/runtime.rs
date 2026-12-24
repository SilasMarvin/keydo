use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Command;
use std::process::Output;

/// Runs `kdc` with only `bin` on its `PATH`.
fn kdc(bin: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_kdc"))
        .args(args)
        .env("PATH", bin)
        .env("HOME", bin)
        .env("KEYDO_LOG_PATH", bin.join("keydo.log"))
        .output()
        .unwrap()
}

fn install_editor(bin: &Path, script: &str) {
    let editor = bin.join("keydo_user_instance");
    fs::write(&editor, format!("#!/bin/sh\n{script}\n")).unwrap();
    fs::set_permissions(&editor, fs::Permissions::from_mode(0o755)).unwrap();
}

#[test]
fn grammar_and_health_jobs_go_to_the_installed_editor() {
    let bin = tempfile::tempdir().unwrap();
    install_editor(bin.path(), r#"echo "editor $*""#);

    for (args, asked) in [
        (&["--grammar", "--fetch"] as &[_], "--fetch-grammars"),
        (&["--grammar", "--build"], "--build-grammars"),
        (&["--grammar", "--fetch", "rust", "lean"], "--fetch-grammars rust lean"),
        (&["--grammar", "--build", "rust", "lean"], "--build-grammars rust lean"),
        (&["--health"], "--health"),
    ] {
        let output = kdc(bin.path(), args);
        assert!(output.status.success(), "{output:?}");
        assert_eq!(String::from_utf8(output.stdout).unwrap(), format!("editor {asked}\n"));
    }
}

#[test]
fn a_job_the_editor_fails_fails_kdc() {
    let bin = tempfile::tempdir().unwrap();
    install_editor(bin.path(), "echo broken >&2; exit 1");

    let output = kdc(bin.path(), &["--health"]);

    assert!(!output.status.success());
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(stderr.starts_with("broken\n"), "{stderr}");
    assert!(stderr.contains("--health, which exited with code "), "{stderr}");
}

#[test]
fn a_missing_editor_is_reported_with_how_to_install_it() {
    let bin = tempfile::tempdir().unwrap();

    let output = kdc(bin.path(), &["--grammar", "--fetch"]);

    assert!(!output.status.success());
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(stderr.contains("kdc --install --config"), "{stderr}");
}
