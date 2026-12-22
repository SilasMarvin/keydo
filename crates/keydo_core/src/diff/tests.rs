use keydo_stdx::range::Range as MarkRange;
use rand::Rng;
use rand::SeedableRng;
use rand::rngs::StdRng;
use rand::seq::IndexedRandom;
use ropey::Rope;
use unicode_segmentation::UnicodeSegmentation;

use super::MAX_REFINED_BYTES;
use super::REFINED_BUDGET;
use super::changes;
use crate::mark::MarkNamespace;
use crate::mark::store::MarkStore;
use crate::selection::Selection;
use crate::transaction::ChangeSet;
use crate::transaction::Operation;

fn turned(before: &str, after: &str) -> String {
    let mut text = Rope::from_str(before);
    assert!(changes(&text, &Rope::from_str(after)).apply(&mut text));
    text.to_string()
}

/// Where each grapheme of `text` starts, in chars, followed by where the last one ends.
fn grapheme_boundaries(text: &str) -> Vec<usize> {
    let mut at = 0;
    let mut boundaries = vec![0];
    for grapheme in text.graphemes(true) {
        at += grapheme.chars().count();
        boundaries.push(at);
    }
    boundaries
}

/// Asserts that every operation starts and ends on a grapheme boundary of both texts.
fn assert_grapheme_aligned(changes: &ChangeSet, before: &str, after: &str) {
    let before_boundaries = grapheme_boundaries(before);
    let after_boundaries = grapheme_boundaries(after);
    let (mut old, mut new) = (0, 0);
    for operation in changes.changes() {
        match operation {
            Operation::Retain(n) => {
                old += n;
                new += n;
            }
            Operation::Delete(n) => old += n,
            Operation::Insert(text) => new += text.chars().count(),
        }
        assert!(before_boundaries.binary_search(&old).is_ok(), "{before:?} split at {old}");
        assert!(after_boundaries.binary_search(&new).is_ok(), "{after:?} split at {new}");
    }
}

/// Where `pos` in `before` lands in `after`, as a cursor there would.
fn cursor_after(changes: &ChangeSet, pos: usize) -> usize {
    Selection::point(pos).map(changes).primary().head
}

struct Spans;

impl MarkNamespace for Spans {
    const NAME: &'static str = "test.diff.spans";
    type Payload = ();
}

/// Where a mark over `range` of `before` covers in `after`, if it survives.
fn mark_after(
    changes: &ChangeSet,
    range: std::ops::Range<usize>,
) -> Option<std::ops::Range<usize>> {
    let mut marks = MarkStore::new();
    let id = marks.get_mut::<Spans>().insert(MarkRange { start: range.start, end: range.end }, ());
    marks.apply(changes);
    marks.resolve(id).map(|mark| mark.range.start..mark.range.end)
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
        ("lf\nlines\n", "lf\r\nlines\r\n"),
        ("no trailing newline", "no trailing newline\n"),
        ("trailing newline\n", "trailing newline"),
        ("", "from nothing\n"),
        ("to nothing\n", ""),
        ("", ""),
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

    assert_eq!(changes.changes_iter().collect::<Vec<_>>(), [(11, 11, Some("d".into()))]);
}

#[test]
fn random_edits_of_random_text_are_reproduced_on_grapheme_boundaries() {
    // Pieces that join into clusters, CRLF pairs and bare CRs when placed side by side.
    const PIECES: &[&str] = &[
        "a", "b", "x", " ", "    ", "\t", "\n", "\n", "\r\n", "\r", "é", "e", "\u{301}", "🦀",
        "\u{200d}", "👩", "🇫", "🇷", "fn", "{", "}", "(", ")", ";",
    ];
    let mut rng = StdRng::seed_from_u64(0xD1FF);
    let random_pieces = |rng: &mut StdRng, max: usize| -> Vec<&str> {
        (0..rng.random_range(0..=max)).map(|_| *PIECES.choose(rng).expect("pieces")).collect()
    };

    for _ in 0..2_000 {
        let before = random_pieces(&mut rng, 60);
        let after = if rng.random_ratio(1, 10) {
            random_pieces(&mut rng, 60)
        } else {
            let mut after = before.clone();
            for _ in 0..rng.random_range(1..=4) {
                let at = rng.random_range(0..=after.len());
                let to = rng.random_range(at..=after.len().min(at + 6));
                let inserted = random_pieces(&mut rng, 4);
                after.splice(at..to, inserted);
            }
            after
        };
        let (before, after) = (before.concat(), after.concat());

        let changes = changes(&Rope::from_str(&before), &Rope::from_str(&after));

        assert_eq!(turned(&before, &after), after, "from {before:?}");
        assert_grapheme_aligned(&changes, &before, &after);
    }
}

#[test]
fn a_cursor_and_a_mark_in_a_reindented_line_stay_on_their_text() {
    let before = "fn main() {\nprintln!(\"hi\");\n}\n";
    let after = "fn main() {\n    println!(\"hi\");\n}\n";
    let changes = changes(&Rope::from_str(before), &Rope::from_str(after));
    let hi = before.find("hi").expect("hi");
    let println = before.find("println").expect("println");

    assert_eq!(&after[cursor_after(&changes, hi)..][..2], "hi");
    let mark = mark_after(&changes, println..println + 7).expect("kept");
    assert_eq!(&after[mark], "println");
}

#[test]
fn a_cursor_and_a_mark_in_a_partly_edited_line_stay_on_their_text() {
    let before = "let total = sum(a, b);\n";
    let after = "let total = checked_sum(a, b, c);\n";
    let changes = changes(&Rope::from_str(before), &Rope::from_str(after));
    let b = before.find("b)").expect("b");
    let sum = before.find("sum").expect("sum");

    assert_eq!(&after[cursor_after(&changes, b)..][..1], "b");
    let mark = mark_after(&changes, sum..sum + 3).expect("kept");
    assert_eq!(&after[mark], "sum");
}

#[test]
fn a_cursor_beside_a_rewrapped_line_stays_on_its_text() {
    let before = "{\nfoo(a);\nbar(b);\n}\n";
    let after = "{\n    foo(\n        a,\n    );\n    bar(b);\n}\n";
    let changes = changes(&Rope::from_str(before), &Rope::from_str(after));
    let b = before.find("b)").expect("b");

    assert_eq!(&after[cursor_after(&changes, b)..][..2], "b)");
}

#[test]
fn a_change_past_the_cap_is_replaced_whole() {
    // The first and last graphemes differ, so the whole line but its line break is the change.
    let text = |inner: usize, end: char| format!("keep\n{end}{}{end}\nkeep\n", "x".repeat(inner));
    let under = MAX_REFINED_BYTES / 2 - 2;
    let over = under + 1;

    let refined = changes(&Rope::from_str(&text(under, 'a')), &Rope::from_str(&text(under, 'b')));
    let whole = changes(&Rope::from_str(&text(over, 'a')), &Rope::from_str(&text(over, 'b')));

    let last = 5 + 1 + under;
    let expected = [(5, 6, Some("b".into())), (last, last + 1, Some("b".into()))];
    assert_eq!(refined.changes_iter().collect::<Vec<_>>(), expected);
    let replaced: Vec<_> = whole.changes_iter().map(|(from, to, _)| (from, to)).collect();
    assert_eq!(replaced, [(5, 5 + over + 2)]);
}

#[test]
fn runs_past_the_budget_are_replaced_whole() {
    // Each run is under the cap; together they spend the budget part way through.
    let inner = MAX_REFINED_BYTES / 2 - 2;
    let runs = REFINED_BUDGET / (2 * inner + 4) + 2;
    let text = |end: char| -> String {
        (0..runs).map(|run| format!("keep{run}\n{end}{}{end}\n", "x".repeat(inner))).collect()
    };

    let changes = changes(&Rope::from_str(&text('a')), &Rope::from_str(&text('b')));

    let sizes: Vec<_> = changes.changes_iter().map(|(from, to, _)| to - from).collect();
    assert_eq!(sizes[..2], [1, 1], "the first run is refined");
    assert_eq!(sizes[sizes.len() - 1], inner + 2, "the last run is replaced whole");
}

#[test]
fn a_small_change_in_a_long_line_is_refined() {
    let text = |value: &str| format!("{{{}\"key\": {value}}}\n", "\"pad\": 0, ".repeat(10_000));
    let before = text("1");

    let changes = changes(&Rope::from_str(&before), &Rope::from_str(&text("2")));

    let at = before.len() - 3;
    assert_eq!(changes.changes_iter().collect::<Vec<_>>(), [(at, at + 1, Some("2".into()))]);
}

#[test]
fn every_line_of_a_reindented_file_keeps_its_cursor() {
    let mut rng = StdRng::seed_from_u64(3);
    let mut lines: Vec<(usize, String)> = Vec::new();
    for function in 0..80 {
        lines.push((0, format!("fn f{function}() {{")));
        for statement in 0..rng.random_range(2..8) {
            if rng.random_bool(0.3) {
                lines.push((1, format!("if x{statement} {{")));
                lines.push((2, format!("call({statement});")));
                lines.push((1, "}".into()));
            } else {
                lines.push((1, format!("let v{statement} = {statement};")));
            }
            if rng.random_bool(0.3) {
                lines.push((0, String::new()));
            }
        }
        lines.push((0, "}".into()));
        lines.push((0, String::new()));
    }
    let indent = |depth: usize, line: &str, width: usize| match line.is_empty() {
        true => 0,
        false => depth * width,
    };
    let render = |width: usize| -> String {
        let rendered = lines
            .iter()
            .map(|(depth, line)| format!("{}{line}\n", " ".repeat(indent(*depth, line, width))));
        rendered.collect()
    };
    let (before, after) = (render(4), render(2));
    let changes = changes(&Rope::from_str(&before), &Rope::from_str(&after));

    // ASCII throughout, so byte offsets are char offsets.
    let (mut old, mut new) = (0, 0);
    for (depth, line) in &lines {
        let (old_indent, new_indent) = (indent(*depth, line, 4), indent(*depth, line, 2));
        if !line.is_empty() {
            let mapped = cursor_after(&changes, old + old_indent);
            assert_eq!(mapped, new + new_indent, "the cursor on {line:?} moved off it");
        }
        old += old_indent + line.len() + 1;
        new += new_indent + line.len() + 1;
    }
}
