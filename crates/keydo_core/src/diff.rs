//! Diffs between ropes: lines matched first, then graphemes within each run of changed lines.
//!
//! Adapted from Helix's `compare_ropes` (helix-core/src/diff.rs).

use imara_diff::Algorithm;
use imara_diff::Diff;
use imara_diff::InternedInput;
use imara_diff::Token;
use ropey::Rope;
use unicode_segmentation::UnicodeSegmentation;

use crate::Tendril;
use crate::transaction::ChangeSet;

/// The most bytes a run of changed lines may span, both texts together, and still be diffed by
/// grapheme. A larger run is replaced whole, which bounds the time a pathological run can take.
const MAX_REFINED_BYTES: usize = 16 * 1024;

/// The most bytes one diff refines by grapheme in all; runs past it are replaced whole, which
/// bounds the time a diff of many pathological runs can take.
const REFINED_BUDGET: usize = 4 * MAX_REFINED_BYTES;

/// The changes that turn `before` into `after`.
///
/// Within each run of changed lines the graphemes are matched too, so text left as it was keeps
/// its place for the cursors and marks on it. Every change starts and ends on a grapheme
/// boundary of both texts, so none splits a CRLF pair or a grapheme cluster. A run of changed
/// lines too large to diff quickly, or past what one diff may spend, is replaced whole.
pub fn changes(before: &Rope, after: &Rope) -> ChangeSet {
    let before_text = before.to_string();
    let after_text = after.to_string();
    let lines = InternedInput::new(before_text.as_str(), after_text.as_str());
    let mut diff = Diff::compute(Algorithm::Histogram, &lines);
    diff.postprocess_lines(&lines);

    let before_starts = line_starts(&before_text);
    let after_starts = line_starts(&after_text);
    let mut changes = ChangeSet::with_capacity(32);
    let mut refiner = Refiner::new();
    let mut done = 0;
    for hunk in diff.hunks() {
        let from = before_starts[hunk.before.start as usize];
        let to = before_starts[hunk.before.end as usize];
        let replacement =
            after_starts[hunk.after.start as usize]..after_starts[hunk.after.end as usize];
        changes.retain(char_len(&before_text[done..from]));
        refiner.refine(&before_text[from..to], &after_text[replacement], &mut changes);
        done = to;
    }
    changes.retain(char_len(&before_text[done..]));
    debug_assert_eq!(changes.len(), before.len_chars());
    changes
}

/// How many bytes `before` and `after` share at their start, and then at their end, in whole
/// graphemes. Both texts start on a grapheme boundary, so each grapheme here is one of the whole
/// text's.
fn common_ends(before: &str, after: &str) -> (usize, usize) {
    let shared = |(before, after): &(&str, &str)| before == after;
    let prefix: usize = before
        .graphemes(true)
        .zip(after.graphemes(true))
        .take_while(shared)
        .map(|(grapheme, _)| grapheme.len())
        .sum();
    let suffix = before[prefix..]
        .graphemes(true)
        .rev()
        .zip(after[prefix..].graphemes(true).rev())
        .take_while(shared)
        .map(|(grapheme, _)| grapheme.len())
        .sum();
    (prefix, suffix)
}

fn char_len(text: &str) -> usize {
    text.chars().count()
}

/// Where each line of `text` starts, in bytes, followed by where the last one ends.
fn line_starts(text: &str) -> Vec<usize> {
    let mut starts = vec![0];
    starts.extend(text.match_indices('\n').map(|(at, _)| at + 1));
    if starts.last() != Some(&text.len()) {
        starts.push(text.len());
    }
    starts
}

/// Diffs runs of changed lines by grapheme, reusing its allocations from one run to the next.
struct Refiner<'a> {
    lines: InternedInput<&'a str>,
    graphemes: InternedInput<&'a str>,
    diff: Diff,
    /// Bytes left of [`REFINED_BUDGET`].
    budget: usize,
}

impl<'a> Refiner<'a> {
    fn new() -> Self {
        Self {
            lines: InternedInput::default(),
            graphemes: InternedInput::default(),
            diff: Diff::default(),
            budget: REFINED_BUDGET,
        }
    }

    /// Appends the changes that turn `before` into `after`, two runs of whole lines.
    ///
    /// Lines alike but for the whitespace around them, as a reindent leaves them, are paired
    /// first, so each grapheme diff stays within one line or one run of rewritten lines: that is
    /// cheaper, and keeps a grapheme from matching its twin on another line.
    fn refine(&mut self, before: &'a str, after: &'a str, changes: &mut ChangeSet) {
        if before.is_empty() || after.is_empty() {
            self.refine_run(before, after, changes);
            return;
        }
        let before_starts = line_starts(before);
        let after_starts = line_starts(after);
        let before_line = |line: usize| &before[before_starts[line]..before_starts[line + 1]];
        let after_line = |line: usize| &after[after_starts[line]..after_starts[line + 1]];
        self.lines.clear();
        self.lines.update_before((0..before_starts.len() - 1).map(|line| before_line(line).trim()));
        self.lines.update_after((0..after_starts.len() - 1).map(|line| after_line(line).trim()));
        let InternedInput { before: before_lines, after: after_lines, interner } = &self.lines;
        self.diff.compute_with(Algorithm::Myers, before_lines, after_lines, interner.num_tokens());
        let runs: Vec<_> = self.diff.hunks().collect();

        // Lines outside the runs pair one to one.
        let (mut old, mut new) = (0, 0);
        for run in runs {
            for (old, new) in (old..run.before.start as usize).zip(new..) {
                self.refine_run(before_line(old), after_line(new), changes);
            }
            (old, new) = (run.before.end as usize, run.after.end as usize);
            let before_run = &before[before_starts[run.before.start as usize]..before_starts[old]];
            let after_run = &after[after_starts[run.after.start as usize]..after_starts[new]];
            self.refine_run(before_run, after_run, changes);
        }
        for (old, new) in (old..before_starts.len() - 1).zip(new..) {
            self.refine_run(before_line(old), after_line(new), changes);
        }
    }

    fn refine_run(&mut self, before: &'a str, after: &'a str, changes: &mut ChangeSet) {
        let (prefix, suffix) = common_ends(before, after);
        let before_changed = &before[prefix..before.len() - suffix];
        let after_changed = &after[prefix..after.len() - suffix];
        changes.retain(char_len(&before[..prefix]));
        let size = before_changed.len() + after_changed.len();
        if before_changed.is_empty()
            || after_changed.is_empty()
            || size > MAX_REFINED_BYTES.min(self.budget)
        {
            changes.insert(after_changed.into());
            changes.delete(char_len(before_changed));
        } else {
            self.budget -= size;
            self.diff_graphemes(before_changed, after_changed, changes);
        }
        changes.retain(char_len(&before[before.len() - suffix..]));
    }

    fn diff_graphemes(&mut self, before: &'a str, after: &'a str, changes: &mut ChangeSet) {
        self.graphemes.clear();
        self.graphemes.update_before(before.graphemes(true));
        self.graphemes.update_after(after.graphemes(true));
        let InternedInput { before, after, interner } = &self.graphemes;
        self.diff.compute_with(Algorithm::Myers, before, after, interner.num_tokens());

        let chars = |tokens: &[Token]| tokens.iter().map(|&token| char_len(interner[token])).sum();
        let mut done = 0;
        for hunk in self.diff.hunks() {
            let (from, to) = (hunk.before.start as usize, hunk.before.end as usize);
            let inserted = &after[hunk.after.start as usize..hunk.after.end as usize];
            changes.retain(chars(&before[done..from]));
            changes.insert(inserted.iter().map(|&token| interner[token]).collect::<Tendril>());
            changes.delete(chars(&before[from..to]));
            done = to;
        }
        changes.retain(chars(&before[done..]));
    }
}

#[cfg(test)]
mod tests;
