//! Line diffs between ropes.

use imara_diff::Algorithm;
use imara_diff::Diff;
use imara_diff::InternedInput;
use ropey::Rope;

use crate::transaction::ChangeSet;
use crate::transaction::Transaction;

/// The changes that turn `before` into `after`, one for each run of changed lines.
pub fn changes(before: &Rope, after: &Rope) -> ChangeSet {
    let before_text = before.to_string();
    let after_text = after.to_string();
    let input = InternedInput::new(before_text.as_str(), after_text.as_str());
    let mut diff = Diff::compute(Algorithm::Histogram, &input);
    diff.postprocess_lines(&input);

    // Where each line of `before` starts, in chars, followed by where the last one ends.
    let mut starts = Vec::with_capacity(input.before.len() + 1);
    let mut at = 0;
    starts.push(at);
    for &line in &input.before {
        at += input.interner[line].chars().count();
        starts.push(at);
    }

    let edits = diff.hunks().map(|hunk| {
        let lines = &input.after[hunk.after.start as usize..hunk.after.end as usize];
        let text: String = lines.iter().map(|&line| input.interner[line]).collect();
        let from = starts[hunk.before.start as usize];
        let to = starts[hunk.before.end as usize];
        (from, to, (!text.is_empty()).then(|| text.into()))
    });
    Transaction::change(before, edits).changes().clone()
}

#[cfg(test)]
mod tests {
    use ropey::Rope;

    use super::changes;

    fn turned(before: &str, after: &str) -> String {
        let mut text = Rope::from_str(before);
        assert!(changes(&text, &Rope::from_str(after)).apply(&mut text));
        text.to_string()
    }

    #[test]
    fn the_same_text_needs_no_change() {
        let text = Rope::from_str("one\ntwo\n");

        assert!(changes(&text, &text.clone()).is_empty());
    }

    #[test]
    fn the_changes_turn_one_text_into_the_other() {
        let cases = [
            ("one\ntwo\nthree\n", "one\n2\nthree\n"),
            ("one\ntwo\n", "zero\none\ntwo\nthree\n"),
            ("one\ntwo\nthree\n", "three\n"),
            ("crlf\r\nlines\r\n", "crlf\nlines\n"),
            ("no trailing newline", "no trailing newline\n"),
            ("", "from nothing\n"),
            ("to nothing\n", ""),
            ("wide 🦀\nchars é\n", "wide 🦀\nchars è\nmore\n"),
        ];

        for (before, after) in cases {
            assert_eq!(turned(before, after), after, "from {before:?}");
        }
    }

    #[test]
    fn unchanged_lines_are_left_alone() {
        let before = Rope::from_str("keep\nchange\nkeep\n");

        let changes = changes(&before, &Rope::from_str("keep\nchanged\nkeep\n"));

        assert_eq!(changes.changes_iter().count(), 1, "one hunk, not a rewrite");
    }
}
