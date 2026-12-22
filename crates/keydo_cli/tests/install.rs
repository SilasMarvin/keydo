use std::fs;
use std::process::Command;

#[test]
fn install_rejects_grammar_flags() {
    let root = tempfile::tempdir().unwrap();
    for flag in ["--fetch", "--build"] {
        let output = Command::new(env!("CARGO_BIN_EXE_kdc"))
            .current_dir(root.path())
            .args(["--install", "--config", ".", flag])
            .output()
            .unwrap();
        assert!(!output.status.success());
        assert!(String::from_utf8_lossy(&output.stderr).contains("require --grammar"));
    }
}

#[test]
fn install_does_not_rewrite_a_stale_workspace_lockfile() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let editor = root.join("editor");
    fs::create_dir_all(editor.join("src")).unwrap();
    fs::write(root.join("Cargo.toml"), "[workspace]\nmembers = [\"editor\"]\nresolver = \"3\"\n")
        .unwrap();
    fs::write(
        editor.join("Cargo.toml"),
        "[package]\nname = \"editor\"\nversion = \"0.2.0\"\nedition = \"2024\"\n",
    )
    .unwrap();
    fs::write(editor.join("src/main.rs"), "fn main() {}").unwrap();
    let lock = "version = 4\n\n[[package]]\nname = \"editor\"\nversion = \"0.1.0\"\n";
    fs::write(root.join("Cargo.lock"), lock).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_kdc"))
        .current_dir(root)
        .env("HOME", root)
        .env("XDG_CACHE_HOME", root)
        .env("KEYDO_LOG_PATH", root.join("keydo.log"))
        .env("CARGO_INSTALL_ROOT", root.join("install"))
        .env("CARGO_NET_OFFLINE", "true")
        .env(
            "RUSTUP_HOME",
            std::env::var_os("RUSTUP_HOME")
                .unwrap_or_else(|| std::env::home_dir().unwrap().join(".rustup").into_os_string()),
        )
        .args(["--install", "--config=~/editor"])
        .output()
        .unwrap();
    assert!(!output.status.success(), "{output:?}");
    assert!(String::from_utf8_lossy(&output.stderr).contains("--locked"), "{output:?}");
    assert_eq!(fs::read_to_string(root.join("Cargo.lock")).unwrap(), lock);
}
