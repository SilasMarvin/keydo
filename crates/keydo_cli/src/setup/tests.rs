use std::cell::RefCell;
use std::ffi::OsStr;
use std::ffi::OsString;
use std::fs;
use std::io::Cursor;
use std::path::Path;
use std::path::PathBuf;
use std::process::Command;

use tempfile::TempDir;

use super::*;
use crate::setup::movement::STARTER_CARGO_TOML;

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

fn record_grammars() -> Result<(), EditorError> {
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
    run_as(path, None, answers, yes, steps)
}

/// Runs setup with `--movement` and scripted answers.
fn run_as(
    path: &Path,
    movement: Option<Movement>,
    answers: &str,
    yes: bool,
    steps: &Steps,
) -> Outcome {
    CALLS.with(|calls| calls.borrow_mut().clear());
    let mut prompt = Prompt { input: Cursor::new(answers.as_bytes()), output: Vec::new(), yes };
    let result = run(path, movement, &mut prompt, steps);
    let output = String::from_utf8(prompt.output).unwrap();
    Outcome { result, output, calls: CALLS.with(|calls| calls.take()) }
}

#[test]
fn yes_writes_the_starter_and_runs_every_step() {
    let scratch = TempDir::new().unwrap();
    let dir = scratch.path().join("keydo");
    let outcome = run_with(&dir, "", true, &RECORDING);
    outcome.result.unwrap();

    for (file, contents) in Movement::Helix.files() {
        assert_eq!(fs::read_to_string(dir.join(file)).unwrap(), contents);
    }
    assert!(outcome.output.contains(
        "  Cargo.toml\n  README.md\n  AGENTS.md\n  src/main.rs\n  src/status_line.rs\n\nBuild and install"
    ));
    assert_eq!(outcome.calls, vec![format!("install {}", dir.display()), "grammars".to_string()]);
}

#[test]
fn starter_is_independent_of_a_surrounding_workspace() {
    let scratch = TempDir::new().unwrap();
    fs::write(scratch.path().join("Cargo.toml"), "[workspace]\n").unwrap();
    let dir = scratch.path().join("my editor");
    run_with(&dir, "", true, &RECORDING).result.unwrap();

    let output = Command::new(env!("CARGO"))
        .current_dir(dir)
        .args(["metadata", "--offline", "--no-deps", "--format-version", "1"])
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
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
    let outcome = run_with(&dir, "\n\nn\nno\n", false, &RECORDING);
    outcome.result.unwrap();

    assert!(dir.join("src/main.rs").exists());
    assert!(outcome.calls.is_empty());
    let install = format!("Install your editor with `kdc --install --config {}`.", dir.display());
    assert!(outcome.output.contains(&install));
    assert!(outcome.output.contains("Fetch and build grammars with `kdc --grammar --fetch`"));
}

#[test]
fn a_failed_install_skips_the_grammars_it_would_have_built() {
    let scratch = TempDir::new().unwrap();
    let dir = scratch.path().join("keydo");
    let steps = Steps { install: failing_install, grammars: record_grammars };
    let outcome = run_with(&dir, "", true, &steps);

    assert!(matches!(outcome.result, Err(SetupError::Install { .. })));
    assert!(outcome.output.contains("\nCould not run cargo locate-project: "));
    assert!(outcome.output.contains("Install your editor with `kdc --install --config"));
    assert!(outcome.output.contains("Fetch and build grammars with `kdc --grammar --fetch`"));
    assert!(outcome.calls.is_empty());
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

#[test]
fn the_menu_takes_a_number_or_a_name_and_asks_again_otherwise() {
    for (answers, expected) in [
        ("\n", Movement::Helix),
        ("2\n", Movement::Vim),
        ("SIMPLE\n", Movement::Simple),
        ("0\n5\nemacs\n4\n", Movement::None),
    ] {
        let scratch = TempDir::new().unwrap();
        let dir = scratch.path().join("keydo");
        let outcome = run_with(&dir, &format!("\n{answers}n\nn\n"), false, &RECORDING);
        outcome.result.unwrap();
        assert_eq!(outcome.output.matches("Movement [1]: ").count(), answers.lines().count());
        for (file, contents) in expected.files() {
            assert_eq!(fs::read_to_string(dir.join(file)).unwrap(), contents, "{expected:?}");
        }
        assert_eq!(dir.join("src/movement.rs").exists(), expected == Movement::None);
    }
}

#[test]
fn end_of_input_at_the_menu_writes_nothing() {
    let scratch = TempDir::new().unwrap();
    let dir = scratch.path().join("keydo");
    let outcome = run_with(&dir, "\n", false, &RECORDING);
    outcome.result.unwrap();
    assert!(!dir.exists());
    assert!(outcome.output.ends_with("Nothing written.\n"));
}

#[test]
fn the_movement_flag_skips_the_menu() {
    let scratch = TempDir::new().unwrap();
    let outcome = run_as(scratch.path(), Some(Movement::Vim), "", true, &RECORDING);
    outcome.result.unwrap();
    assert!(!outcome.output.contains("How do you want to edit?"));
    assert!(outcome.output.contains(" with Vim movement\n"));
    let main = fs::read_to_string(scratch.path().join("src/main.rs")).unwrap();
    assert!(main.contains("VimMovementPlugin"));
}

#[test]
fn an_editor_that_has_a_movement_is_not_asked_for_one() {
    let scratch = TempDir::new().unwrap();
    run_as(scratch.path(), Some(Movement::Vim), "", true, &RECORDING).result.unwrap();
    fs::remove_file(scratch.path().join("README.md")).unwrap();

    let outcome = run_as(scratch.path(), Some(Movement::Simple), "", true, &RECORDING);
    outcome.result.unwrap();
    assert!(outcome.output.contains("--movement changes nothing"));
    assert!(!outcome.output.contains("How do you want to edit?"));
    assert!(scratch.path().join("README.md").exists());
    let main = fs::read_to_string(scratch.path().join("src/main.rs")).unwrap();
    assert!(main.contains("VimMovementPlugin"));
}

#[test]
fn a_kept_manifest_or_main_is_named_before_the_menu() {
    for kept in ["Cargo.toml", "src/main.rs"] {
        let scratch = TempDir::new().unwrap();
        fs::create_dir(scratch.path().join("src")).unwrap();
        fs::write(scratch.path().join(kept), "mine").unwrap();
        let outcome = run_with(scratch.path(), "", true, &RECORDING);
        outcome.result.unwrap();
        assert!(outcome.output.contains(&format!("Keeping your {kept}. Pick the movement")));
    }
}

#[test]
fn each_starter_depends_on_exactly_the_crates_it_uses() {
    for &movement in Movement::value_variants() {
        let files = movement.files();
        let manifest: toml::Table = files[0].1.parse().unwrap();
        let sources: String = files
            .iter()
            .filter(|(file, _)| file.ends_with(".rs"))
            .map(|(_, contents)| contents.as_ref())
            .collect();
        for (name, _) in
            STARTER_CARGO_TOML.parse::<toml::Table>().unwrap()["dependencies"].as_table().unwrap()
        {
            assert_eq!(
                manifest["dependencies"].get(name).is_some(),
                sources.contains(&format!("{name}::")),
                "{name} in {movement:?}"
            );
        }
    }
}

/// Catches a plugin added to one starter and forgotten in the others.
#[test]
fn starters_differ_only_in_movement_plugins() {
    let plugins = |movement: Movement| -> Vec<String> {
        let files = movement.files();
        let (_, main) = files.iter().find(|(file, _)| *file == "src/main.rs").unwrap();
        main.lines()
            .filter_map(|line| line.trim().strip_prefix(".add_plugin("))
            .filter(|plugin| !plugin.contains("Movement") && !plugin.starts_with("Flash"))
            .map(str::to_string)
            .collect()
    };
    let helix = plugins(Movement::Helix);
    assert!(!helix.is_empty());
    for &movement in Movement::value_variants() {
        assert_eq!(plugins(movement), helix, "{movement:?}");
    }
}
