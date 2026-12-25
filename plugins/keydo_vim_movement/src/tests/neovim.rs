//! Neovim as the reference: what it does with each case, recorded in `recorded.json`.
//!
//! After changing the cases, record them again with `KEYDO_RECORD_NEOVIM=1`. To look for new
//! differences, run the ignored test, which makes up cases and plays them in the `nvim` on the
//! `PATH`; `KEYDO_FUZZ_SEED` and `KEYDO_FUZZ_CASES` choose which and how many.

use std::collections::HashSet;
use std::fs;
use std::path::Path;
use std::process::Command;

use serde::Deserialize;
use serde::Serialize;

use crate::tests::assert_same;
use crate::tests::cases::Case;
use crate::tests::cases::generated;
use crate::tests::cases::listed;
use crate::tests::differences::KNOWN;

/// The buffer, cursor and unnamed register after a step.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Outcome {
    pub(super) text: String,
    pub(super) line: usize,
    pub(super) column: usize,
    pub(super) register: String,
}

const RECORDED: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/src/tests/recorded.json");

/// A case and what each of its steps left behind in Neovim.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct Recording {
    #[serde(flatten)]
    pub(super) case: Case,
    pub(super) steps: Vec<Outcome>,
}

#[derive(Deserialize)]
struct Recordings {
    cases: Vec<Recording>,
}

/// Plays `cases` in Neovim.
fn ask(cases: Vec<Case>) -> Vec<Recording> {
    let dir = std::env::temp_dir().join(format!("keydo-vim-{}", std::process::id()));
    fs::create_dir_all(&dir).expect("a temporary directory");
    let (asked, answered) = (dir.join("cases.json"), dir.join("results.json"));
    let asks: Vec<_> = cases.iter().map(Case::for_neovim).collect();
    fs::write(&asked, serde_json::to_string(&asks).expect("cases")).expect("cases to write");
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/neovim.lua");
    let output = Command::new("nvim")
        .args(["--clean", "--headless", "--cmd", "let g:loaded_matchit = 1", "-l"])
        .args([&script, &asked, &answered])
        .output()
        .expect("nvim runs");
    let results = fs::read_to_string(&answered).unwrap_or_else(|_| {
        panic!("Neovim gave no results: {}", String::from_utf8_lossy(&output.stderr))
    });
    fs::remove_dir_all(&dir).expect("the directory to remove");
    let results: Vec<Vec<Outcome>> = serde_json::from_str(&results).expect("results");
    assert_eq!(cases.len(), results.len(), "a result per case");
    cases.into_iter().zip(results).map(|(case, steps)| Recording { case, steps }).collect()
}

/// Records what Neovim does with the listed cases and some made up, a line for each.
fn record() {
    let output = Command::new("nvim").arg("--version").output().expect("nvim runs");
    let version = String::from_utf8_lossy(&output.stdout);
    let version = version.lines().next().expect("a version").to_owned();
    let lines: Vec<_> = ask([listed(), generated(1, 1000)].concat())
        .iter()
        .map(|recording| serde_json::to_string(recording).expect("a recording"))
        .collect();
    let lines = lines.join(",\n");
    let recorded = format!("{{\"neovim\":\"{version}\",\"cases\":[\n{lines}\n]}}\n");
    fs::write(RECORDED, recorded).expect("recordings to write");
}

#[test]
fn keys_do_what_they_do_in_neovim() {
    if std::env::var_os("KEYDO_RECORD_NEOVIM").is_some() {
        record();
    }
    let recorded = fs::read_to_string(RECORDED).expect("recordings");
    let recorded: Recordings = serde_json::from_str(&recorded).expect("recordings");
    let played: HashSet<_> = recorded.cases.iter().map(|it| it.case.to_string()).collect();
    let missing = listed().into_iter().find(|case| !played.contains(&case.to_string()));
    assert!(missing.is_none(), "to be recorded: {}", missing.expect("a case"));
    let known: Vec<_> = assert_same(&recorded.cases, 0).into_iter().collect();
    // More than before means that a reason hides something new.
    assert_eq!(known, KNOWN);
}

#[test]
#[ignore = "needs nvim"]
fn made_up_keys_do_what_they_do_in_neovim() {
    let var = |name| std::env::var(name).ok().and_then(|value| value.parse().ok());
    let seed = var("KEYDO_FUZZ_SEED").unwrap_or(0);
    let count = var("KEYDO_FUZZ_CASES").unwrap_or(5000) as usize;
    // A few in ten thousand reach corners not worth following Neovim into.
    assert_same(&ask(generated(seed, count)), count / 200);
}
