use std::fs;
use std::path::Path;
use std::process::Command;

fn health(root: &Path) -> String {
    let output = Command::new(env!("CARGO_BIN_EXE_kdc"))
        .arg("--health")
        .env("HOME", root)
        .env("XDG_CONFIG_HOME", root)
        .env("XDG_CACHE_HOME", root)
        .env("KEYDO_LOG_PATH", root.join("keydo.log"))
        .env("KEYDO_RUNTIME", root.join("runtime"))
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn health_checks_installed_grammars_even_when_filtered_out_of_builds() {
    let home = tempfile::tempdir().unwrap();
    let root = home.path();
    let config = if cfg!(target_os = "macos") {
        root.join("Library/Application Support/com.keydo.keydo")
    } else {
        root.join("keydo")
    };
    fs::create_dir_all(&config).unwrap();
    fs::write(config.join("languages.toml"), r#"use-grammars = { only = ["python"] }"#).unwrap();
    let dir = root.join("runtime/grammars");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("rust.so"), b"broken library").unwrap();
    let report = health(root);
    let row = report.lines().find(|line| line.starts_with("rust ")).unwrap();
    assert_eq!(row.split_whitespace().collect::<Vec<_>>(), ["rust", "NONE", "ERROR", "bundled"]);
    assert!(report.contains("Failed to load grammar 'rust': "), "{report}");
}

#[test]
fn health_reports_the_effective_highlight_query() {
    let home = tempfile::tempdir().unwrap();
    let root = home.path();
    let runtime = root.join("runtime");
    let highlights = runtime.join("queries/rust/highlights.scm");
    let check = |expected: &str| {
        let report = health(root);
        let row = report.lines().find(|line| line.starts_with("rust ")).unwrap();
        assert_eq!(row.split_whitespace().last(), Some(expected), "{report}");
    };

    check("bundled");
    assert!(!runtime.exists());
    fs::create_dir_all(highlights.parent().unwrap()).unwrap();
    fs::write(&highlights, "(identifier) @variable").unwrap();
    check("file");
    fs::write(&highlights, "").unwrap();
    check("EMPTY");
    fs::write(&highlights, [0xff]).unwrap();
    check("ERROR");
}
