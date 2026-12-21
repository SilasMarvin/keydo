use std::cell::RefCell;
use std::ffi::OsString;
use std::fs;
use std::io::Cursor;
use std::path::Path;
use std::path::PathBuf;

use tempfile::TempDir;

use super::*;

thread_local! {
    static CALLS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

fn record_install(path: &Path) -> Result<(), InstallError> {
    CALLS.with(|calls| calls.borrow_mut().push(format!("install {}", path.display())));
    Ok(())
}

fn failing_install(_path: &Path) -> Result<(), InstallError> {
    install::install(Path::new("/nonexistent/kdc-setup-test"))
}

fn record_grammars() -> Result<(), GrammarError> {
    CALLS.with(|calls| calls.borrow_mut().push("grammars".to_string()));
    Ok(())
}

const RECORDING: Steps = Steps { install: record_install, grammars: record_grammars };

struct Outcome {
    result: Result<(), SetupError>,
    output: String,
    calls: Vec<String>,
}

/// Runs setup with scripted answers.
fn run_with(path: &Path, answers: &str, yes: bool, steps: &Steps) -> Outcome {
    CALLS.with(|calls| calls.borrow_mut().clear());
    let mut prompt = Prompt { input: Cursor::new(answers.as_bytes()), output: Vec::new(), yes };
    let result = run(path, &mut prompt, steps);
    let output = String::from_utf8(prompt.output).unwrap();
    Outcome { result, output, calls: CALLS.with(|calls| calls.take()) }
}

#[test]
fn yes_writes_the_starter_and_runs_every_step() {
    let scratch = TempDir::new().unwrap();
    let dir = scratch.path().join("keydo");
    let outcome = run_with(&dir, "", true, &RECORDING);
    outcome.result.unwrap();

    for (file, contents) in STARTER_FILES {
        assert_eq!(fs::read_to_string(dir.join(file)).unwrap(), contents);
    }
    assert!(
        outcome.output.contains("  Cargo.toml\n  README.md\n  src/main.rs\n\nBuild and install")
    );
    assert_eq!(outcome.calls, vec![format!("install {}", dir.display()), "grammars".to_string()]);
}

#[test]
fn declining_creation_writes_nothing() {
    let scratch = TempDir::new().unwrap();
    let dir = scratch.path().join("keydo");
    let outcome = run_with(&dir, "n\n", false, &RECORDING);
    outcome.result.unwrap();

    assert!(!dir.exists());
    assert!(outcome.output.ends_with("Nothing written.\n"));
    assert!(outcome.calls.is_empty());
}

#[test]
fn declined_steps_are_printed_as_commands() {
    let scratch = TempDir::new().unwrap();
    let dir = scratch.path().join("keydo");
    let outcome = run_with(&dir, "\nn\nno\n", false, &RECORDING);
    outcome.result.unwrap();

    assert!(dir.join("src/main.rs").exists());
    assert!(outcome.calls.is_empty());
    let install = format!("Install your editor with `kdc --install --config {}`.", dir.display());
    assert!(outcome.output.contains(&install));
    assert!(outcome.output.contains("Fetch and build grammars with `kdc --grammar --fetch`"));
}

#[test]
fn a_failed_install_still_offers_grammars_then_fails() {
    let scratch = TempDir::new().unwrap();
    let dir = scratch.path().join("keydo");
    let steps = Steps { install: failing_install, grammars: record_grammars };
    let outcome = run_with(&dir, "", true, &steps);

    assert!(matches!(outcome.result, Err(SetupError::Install { .. })));
    assert!(outcome.output.contains("Install failed: "));
    assert!(outcome.output.contains("Install your editor with `kdc --install --config"));
    assert_eq!(outcome.calls, vec!["grammars".to_string()]);
}

#[test]
fn keeps_existing_files_and_writes_the_missing_ones() {
    let scratch = TempDir::new().unwrap();
    fs::write(scratch.path().join("Cargo.toml"), "mine").unwrap();
    fs::write(scratch.path().join("notes.txt"), "unrelated").unwrap();

    let outcome = run_with(scratch.path(), "", true, &RECORDING);
    outcome.result.unwrap();

    assert_eq!(fs::read_to_string(scratch.path().join("Cargo.toml")).unwrap(), "mine");
    assert_eq!(fs::read_to_string(scratch.path().join("notes.txt")).unwrap(), "unrelated");
    assert!(scratch.path().join("src/main.rs").exists());
    assert!(outcome.output.contains("  Cargo.toml (kept existing)\n  README.md\n"));
    assert_eq!(outcome.calls.len(), 2);
}

#[test]
fn an_existing_editor_goes_straight_to_install() {
    let scratch = TempDir::new().unwrap();
    run_with(scratch.path(), "", true, &RECORDING).result.unwrap();

    let outcome = run_with(scratch.path(), "\nn\n", false, &RECORDING);
    outcome.result.unwrap();
    assert!(
        outcome
            .output
            .starts_with(&format!("Found your editor at {}\n\nBuild", scratch.path().display()))
    );
    assert!(!outcome.output.contains("Create your editor"));
    assert_eq!(outcome.calls, vec![format!("install {}", scratch.path().display())]);
}

#[test]
fn refuses_a_file_at_the_target() {
    let scratch = TempDir::new().unwrap();
    let file = scratch.path().join("keydo");
    fs::write(&file, "not a directory").unwrap();

    let outcome = run_with(&file, "", true, &RECORDING);
    assert!(matches!(outcome.result, Err(SetupError::Inspect { .. })));
}

#[test]
fn fills_an_existing_empty_directory() {
    let scratch = TempDir::new().unwrap();
    let outcome = run_with(scratch.path(), "", true, &RECORDING);
    outcome.result.unwrap();
    assert!(scratch.path().join("Cargo.toml").exists());
}

#[test]
fn confirm_reasks_until_it_understands_and_treats_end_of_input_as_no() {
    let answers = "maybe\nYES\n\nN\n";
    let mut prompt =
        Prompt { input: Cursor::new(answers.as_bytes()), output: Vec::new(), yes: false };
    assert!(prompt.confirm("first?").unwrap());
    assert!(prompt.confirm("second?").unwrap());
    assert!(!prompt.confirm("third?").unwrap());
    assert!(!prompt.confirm("fourth?").unwrap());
    let output = String::from_utf8(prompt.output).unwrap();
    assert_eq!(output.matches("first? [Y/n] ").count(), 2);
}

#[test]
fn default_dir_prefers_xdg_config_home() {
    let xdg = Some(OsString::from("/xdg"));
    let home = Some(OsString::from("/home/me"));
    assert_eq!(default_dir(xdg, home.clone()), Some(PathBuf::from("/xdg/keydo")));
    assert_eq!(
        default_dir(Some(OsString::new()), home.clone()),
        Some(PathBuf::from("/home/me/.config/keydo"))
    );
    assert_eq!(default_dir(None, home), Some(PathBuf::from("/home/me/.config/keydo")));
    assert_eq!(default_dir(None, None), None);
}

#[test]
fn expand_home_replaces_only_a_leading_tilde() {
    let home = Some(OsStr::new("/home/me"));
    assert_eq!(expand_home(Path::new("~/ed"), home), Some(PathBuf::from("/home/me/ed")));
    assert_eq!(expand_home(Path::new("~"), home), Some(PathBuf::from("/home/me")));
    assert_eq!(expand_home(Path::new("a/~/ed"), home), Some(PathBuf::from("a/~/ed")));
    assert_eq!(expand_home(Path::new("a/ed"), None), Some(PathBuf::from("a/ed")));
    assert_eq!(expand_home(Path::new("~/ed"), None), None);
}

#[test]
fn shell_word_quotes_only_when_needed() {
    assert_eq!(shell_word(Path::new("/home/me/.config/keydo")), "/home/me/.config/keydo");
    assert_eq!(shell_word(Path::new("/Users/a b/keydo")), "'/Users/a b/keydo'");
    assert_eq!(shell_word(Path::new("/it's")), r"'/it'\''s'");
}

#[test]
fn starter_depends_on_this_keydo_version() {
    let manifest: toml::Table = STARTER_CARGO_TOML.parse().unwrap();
    assert_eq!(manifest["package"]["name"].as_str(), Some("keydo_user_instance"));

    let dependencies = manifest["dependencies"].as_table().unwrap();
    let keydo: Vec<_> = dependencies.iter().filter(|(name, _)| name.starts_with("keydo")).collect();
    assert!(!keydo.is_empty());
    for (name, requirement) in keydo {
        assert_eq!(requirement.as_str(), Some(env!("CARGO_PKG_VERSION")), "{name}");
    }
}

/// Each keydo crate the starter names is patched to this repo and released at kdc's version.
#[test]
fn starter_crates_are_patched_to_crates_at_this_version() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let read_toml = |path: &Path| -> toml::Table {
        fs::read_to_string(path).unwrap().parse().unwrap_or_else(|err| panic!("{path:?}: {err}"))
    };
    let starter: toml::Table = STARTER_CARGO_TOML.parse().unwrap();
    let cargo_config = read_toml(&repo.join("starter_config/.cargo/config.toml"));
    let patches = cargo_config["patch"]["crates-io"].as_table().unwrap();

    let named: Vec<_> = starter["dependencies"]
        .as_table()
        .unwrap()
        .keys()
        .filter(|name| name.starts_with("keydo"))
        .collect();
    let patched: Vec<_> = patches.keys().collect();
    assert_eq!(named, patched);

    let workspace_version = read_toml(&repo.join("Cargo.toml"))["workspace"]["package"]["version"]
        .as_str()
        .unwrap()
        .to_owned();
    for (name, patch) in patches {
        let dir = repo.join("starter_config").join(patch["path"].as_str().unwrap());
        let manifest = read_toml(&dir.join("Cargo.toml"));
        let package = manifest["package"].as_table().unwrap();
        assert_eq!(package["name"].as_str(), Some(name.as_str()));
        let version = match &package["version"] {
            toml::Value::String(version) => version.clone(),
            _ => workspace_version.clone(),
        };
        assert_eq!(version, env!("CARGO_PKG_VERSION"), "{name}");
    }
}
