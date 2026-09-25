//! Parity against a recorded reference editor: the verdicts, per-spec reports and ratchet a
//! plugin's parity test builds from what it replays through [`Headless`].
//!
//! What a corpus looks like, how a spec is staged and replayed, and which observables it records
//! belong to the reference (nvim, helix), so each movement plugin's tests own that part. This
//! module is what they share:
//!
//! - [`compare`] gives each observable its own [`Verdict`], so a report says which property
//!   differs, not only that something does. An observable the plugin cannot report (a jumplist it
//!   does not have) is [`Verdict::Unobservable`].
//! - [`Status::of`] turns a spec's verdicts into its status. No mismatches but some unobservable
//!   fields is [`Status::Partial`], so a gap never passes as parity.
//! - [`Report::check_ratchet`] fails when a spec listed as matching stops matching.
//! - [`check_view`] stops a run whose editor does not get the [`View`] the reference recorded with:
//!   view-relative motions and scrolling would be compared against a different screen.

use std::collections::BTreeSet;
use std::fmt;
use std::fs;
use std::path::Path;
use std::path::PathBuf;

use serde::Deserialize;
use snafu::ResultExt;
use snafu::Snafu;

use crate::Keydo;
use crate::testing::Headless;
use crate::testing::HeadlessError;

/// Set to rewrite the ratchet file from the current run instead of checking against it.
pub const BLESS_ENV: &str = "KEYDO_PARITY_BLESS";

#[derive(Debug, Snafu)]
pub enum ParityError {
    #[snafu(display("Could not drive keydo for spec {id}"))]
    Drive { source: Box<HeadlessError>, id: String },

    #[snafu(display("The editor got {actual:?}; the recording ran with {recorded:?}"))]
    View { recorded: View, actual: Option<View> },

    #[snafu(display("Could not write {}", path.display()))]
    Write { source: std::io::Error, path: PathBuf },

    #[snafu(display("{count} spec(s) listed in {} no longer match:\n{ids}", path.display()))]
    Regressed { count: usize, ids: String, path: PathBuf },
}

/// What the reference's view was while it recorded, as its `results.json` states it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub struct View {
    /// Columns and rows of text: the window less status line, command line and gutters.
    pub text_area: [u16; 2],
    pub scrolloff: u16,
}

/// The smallest run of lines that differs between two buffers.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct LineChange {
    /// 1-based.
    pub first: usize,
    pub removed: Vec<String>,
    pub added: Vec<String>,
}

impl LineChange {
    pub fn between(before: &[String], after: &[String]) -> Self {
        let mut first = 0;
        while first < before.len() && first < after.len() && before[first] == after[first] {
            first += 1;
        }
        let (mut end_before, mut end_after) = (before.len(), after.len());
        while end_before > first
            && end_after > first
            && before[end_before - 1] == after[end_after - 1]
        {
            end_before -= 1;
            end_after -= 1;
        }
        Self {
            first: first + 1,
            removed: before[first..end_before].to_vec(),
            added: after[first..end_after].to_vec(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    Match,
    Mismatch { expected: String, actual: String },
    Unobservable,
}

#[derive(Debug, Clone)]
pub struct Field {
    pub name: &'static str,
    pub verdict: Verdict,
}

/// `expected` is what the reference recorded; `actual` is `None` when keydo cannot report it.
pub fn compare<T: PartialEq + fmt::Debug>(
    name: &'static str,
    expected: Option<T>,
    actual: Option<T>,
) -> Field {
    let verdict = match (expected, actual) {
        (_, None) => Verdict::Unobservable,
        (Some(e), Some(a)) if e == a => Verdict::Match,
        (e, Some(a)) => Verdict::Mismatch { expected: format!("{e:?}"), actual: format!("{a:?}") },
    };
    Field { name, verdict }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    Pass,
    Partial,
    Fail,
    Unsupported(String),
}

impl Status {
    /// Fail on any mismatch; otherwise partial if anything was unobservable.
    pub fn of(fields: &[Field]) -> Self {
        if fields.iter().any(|f| matches!(f.verdict, Verdict::Mismatch { .. })) {
            Self::Fail
        } else if fields.iter().any(|f| f.verdict == Verdict::Unobservable) {
            Self::Partial
        } else {
            Self::Pass
        }
    }
}

#[derive(Debug, Clone)]
pub struct SpecReport {
    pub id: String,
    pub keys: String,
    pub status: Status,
    pub fields: Vec<Field>,
}

impl SpecReport {
    /// No observable differs from the reference.
    pub fn matches(&self) -> bool {
        matches!(self.status, Status::Pass | Status::Partial)
    }
}

pub struct Report {
    /// The recorded editor's name (`nvim`), as the report prints it.
    pub reference: &'static str,
    pub specs: Vec<SpecReport>,
}

impl Report {
    pub fn count(&self, pred: impl Fn(&Status) -> bool) -> usize {
        self.specs.iter().filter(|s| pred(&s.status)).count()
    }

    /// Checks the ids listed in `path` (one per line, `#` comments) still match, so parity can only
    /// ratchet up. With [`BLESS_ENV`] set, rewrites the file from this run instead.
    pub fn check_ratchet(&self, path: &Path) -> Result<(), ParityError> {
        let matching: BTreeSet<&str> =
            self.specs.iter().filter(|s| s.matches()).map(|s| s.id.as_str()).collect();

        if std::env::var_os(BLESS_ENV).is_some() {
            let mut out = format!(
                "# Specs that match {}. Checked by the parity test; regenerate with {BLESS_ENV}=1.\n",
                self.reference,
            );
            for id in &matching {
                out.push_str(id);
                out.push('\n');
            }
            return fs::write(path, out).context(WriteSnafu { path });
        }

        let listed = fs::read_to_string(path).unwrap_or_default();
        let regressed: Vec<&str> = listed
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
            .filter(|id| !matching.contains(id))
            .collect();
        if regressed.is_empty() {
            return Ok(());
        }
        RegressedSnafu { count: regressed.len(), ids: regressed.join("\n"), path }.fail()
    }
}

/// A summary line, then every non-matching spec with the fields that differ.
impl fmt::Display for Report {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(
            f,
            "parity: {} specs — {} pass, {} partial, {} fail, {} unsupported",
            self.specs.len(),
            self.count(|s| *s == Status::Pass),
            self.count(|s| *s == Status::Partial),
            self.count(|s| *s == Status::Fail),
            self.count(|s| matches!(s, Status::Unsupported(_))),
        )?;
        for spec in &self.specs {
            match &spec.status {
                Status::Pass | Status::Partial => {}
                Status::Unsupported(reason) => {
                    writeln!(f, "  unsupported {:<24} {:?}: {reason}", spec.id, spec.keys)?
                }
                Status::Fail => {
                    writeln!(f, "  FAIL {:<24} {:?}", spec.id, spec.keys)?;
                    for field in &spec.fields {
                        if let Verdict::Mismatch { expected, actual } = &field.verdict {
                            writeln!(
                                f,
                                "      {}: {} {expected}, keydo {actual}",
                                field.name, self.reference
                            )?;
                        }
                    }
                }
            }
        }
        Ok(())
    }
}

/// Fails unless `keydo`'s editor, opened on `text` in a window the size of `recorded`'s text
/// area, gets all of it (no gutter or docked widget taking rows or columns) and scrolls with the
/// same scrolloff.
pub fn check_view(keydo: Keydo, text: &str, recorded: View) -> Result<(), ParityError> {
    let [width, height] = recorded.text_area;
    let headless = Headless::open(keydo, text, width, height)
        .map_err(|source| ParityError::Drive { source: Box::new(source), id: "<view>".into() })?;
    let actual = headless.editor().and_then(|editor| {
        let area = editor.document.state.last_area?;
        Some(View {
            text_area: [area.width, area.height],
            scrolloff: editor.document.state.scrolloff,
        })
    });
    if actual == Some(recorded) {
        return Ok(());
    }
    ViewSnafu { recorded, actual }.fail()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn owned(lines: &[&str]) -> Vec<String> {
        lines.iter().map(|l| (*l).to_owned()).collect()
    }

    #[test]
    fn line_change_is_the_smallest_differing_run() {
        let change = LineChange::between(&owned(&["a", "b", "c", "d"]), &owned(&["a", "x", "d"]));
        assert_eq!(
            change,
            LineChange { first: 2, removed: owned(&["b", "c"]), added: owned(&["x"]) }
        );
    }

    #[test]
    fn no_change_is_empty_past_the_end() {
        // What nvim records for an operator that did nothing.
        let change = LineChange::between(&owned(&["a", "b"]), &owned(&["a", "b"]));
        assert_eq!(change, LineChange { first: 3, removed: Vec::new(), added: Vec::new() });
    }

    #[test]
    fn an_unreported_field_is_unobservable_not_a_match() {
        assert_eq!(compare::<bool>("jump", Some(true), None).verdict, Verdict::Unobservable);
        assert_eq!(compare("cursor", Some([1, 2]), Some([1, 2])).verdict, Verdict::Match);
        assert!(matches!(
            compare("cursor", Some([1, 2]), Some([1, 3])).verdict,
            Verdict::Mismatch { .. }
        ));
    }

    #[test]
    fn a_gap_is_partial_and_a_mismatch_fails() {
        let matched = compare("cursor", Some(1), Some(1));
        let gap = compare::<bool>("jump", Some(true), None);
        let mismatch = compare("mode", Some("n"), Some("i"));
        assert_eq!(Status::of(std::slice::from_ref(&matched)), Status::Pass);
        assert_eq!(Status::of(&[matched.clone(), gap.clone()]), Status::Partial);
        assert_eq!(Status::of(&[matched, gap, mismatch]), Status::Fail);
    }
}
