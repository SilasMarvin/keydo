//! The recorded nvim corpus in `plans/vim-movement/`, and the harness that will replay it.
//!
//! Once the plugin exists, this runs the corpus through a `VimAdapter`:
//!
//! ```ignore
//! let report = nvim::run(&corpus(), &VimAdapter)?;
//! println!("{report}");
//! report.check_ratchet(Path::new("tests/parity-matching.txt"))?;
//! ```

mod nvim;

use std::path::Path;

use keydo::testing::parity::View;
use nvim::Corpus;
use nvim::Spec;
use ropey::Rope;

fn corpus() -> Corpus {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plans/vim-movement");
    Corpus::load(&dir).expect("the recorded corpus loads")
}

fn spec(setup: Vec<String>, keys: &str) -> Spec {
    Spec {
        id: "x".into(),
        keys: keys.into(),
        start: [1, 0],
        setup,
        opts: Vec::new(),
        topline: None,
        op: None,
        op_keys: None,
        no_op: false,
        keep_jumps: false,
    }
}

#[test]
fn every_spec_has_a_recorded_result() {
    assert!(!corpus().cases.is_empty());
}

#[test]
fn the_recording_ran_in_nvims_default_view() {
    let corpus = corpus();
    assert_eq!(corpus.view, View { text_area: [80, 22], scrolloff: 0 }, "nvim {}", corpus.nvim);
}

#[test]
fn lines_match_nvim_for_a_trailing_newline() {
    assert_eq!(nvim::lines(&Rope::from_str("a\nb\n")), ["a", "b"]);
    assert_eq!(nvim::lines(&Rope::from_str("a\nb")), ["a", "b"]);
}

#[test]
fn vim_only_setup_is_unsupported() {
    assert!(nvim::unsupported(&spec(vec!["normal! fe".into()], ";")).is_some());
    assert!(nvim::unsupported(&spec(Vec::new(), "<S-+>")).is_some());
    assert!(nvim::unsupported(&spec(Vec::new(), "3w")).is_none());
}
