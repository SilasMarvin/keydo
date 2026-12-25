use keydo_core::selection::Range as SelectionRange;
use keydo_types::WindowId;

use super::*;

const INSERT: ModeId = ModeId::new("test.insert");

fn origin() -> Origin {
    Origin { window: WindowId::new(1), mode: INSERT }
}

/// Types `typed` into `text` at each of `at`, as one edit, following it in `pending`.
fn type_at(pending: &mut Pending, text: &mut Rope, at: &[usize], typed: &str, table: &Table) {
    let changes = at.iter().map(|&pos| (pos, pos, Some(Tendril::from(typed))));
    let transaction = Transaction::change(text, changes);
    transaction.apply(text);
    pending.follow(transaction.changes(), pending.version + 1, Some((origin(), '\\')), table);
}

fn typed(table: &Table, keys: &str) -> (Rope, Pending) {
    let mut text = Rope::new();
    let mut pending = Pending::default();
    for key in keys.chars() {
        let end = text.len_chars();
        type_at(&mut pending, &mut text, &[end], &key.to_string(), table);
    }
    (text, pending)
}

/// Each one's range as `(start, end)`.
fn spans<'a>(tracked: impl IntoIterator<Item = &'a Tracked>) -> Vec<(usize, usize)> {
    tracked.into_iter().map(|it| (it.range().start, it.range().end)).collect()
}

#[test]
fn a_leader_starts_an_abbreviation_that_grows_with_what_follows() {
    let (_, pending) = typed(&Table::lean(), "x \\alp");

    assert_eq!(spans(pending.iter()), [(2, 6)]);
}

#[test]
fn a_char_that_begins_no_key_finishes_the_abbreviation_without_joining_it() {
    let table = Table::lean();
    let (_, mut pending) = typed(&table, "\\sigma ");

    let due = pending.take_due(&table, true);

    assert_eq!(spans(&due), [(0, 6)]);
    assert!(pending.is_empty());
}

#[test]
fn an_abbreviation_that_begins_a_longer_key_waits() {
    let table = Table::lean();
    let (_, mut pending) = typed(&table, "\\sigma");

    assert!(pending.take_due(&table, true).is_empty());
}

#[test]
fn a_unique_complete_abbreviation_is_due_only_when_eager() {
    let table = Table::lean();
    let (_, mut pending) = typed(&table, "\\alpha");

    assert!(pending.take_due(&table, false).is_empty());
    assert_eq!(pending.take_due(&table, true).len(), 1);
}

#[test]
fn typing_before_an_abbreviation_moves_it_and_deleting_its_leader_drops_it() {
    let table = Table::lean();
    let (mut text, mut pending) = typed(&table, "\\al");

    type_at(&mut pending, &mut text, &[0], "xy", &table);
    assert_eq!(spans(pending.iter()), [(2, 5)]);

    let transaction = Transaction::change(&text, [(1, 3, None)].into_iter());
    transaction.apply(&mut text);
    pending.follow(transaction.changes(), pending.version + 1, None, &table);
    assert!(pending.is_empty());
}

#[test]
fn a_leader_after_a_leader_joins_the_first_instead_of_starting_another() {
    let table = Table::lean();
    let (_, mut pending) = typed(&table, "\\\\");

    let due = pending.take_due(&table, true);

    assert_eq!(spans(&due), [(0, 2)]);
    assert_eq!(replacements(&due, &table)[0].text, "\\");
}

#[test]
fn text_not_typed_starts_nothing() {
    let table = Table::lean();
    let mut text = Rope::new();
    let mut pending = Pending::default();
    let transaction = Transaction::change(&text, [(0, 0, Some(Tendril::from("\\")))].into_iter());
    transaction.apply(&mut text);

    pending.follow(transaction.changes(), 1, None, &table);

    assert!(pending.is_empty());
}

#[test]
fn several_cursors_track_one_abbreviation_each() {
    let table = Table::lean();
    let mut text = Rope::from_str("a\nb\n");
    let mut pending = Pending::default();

    for key in ["\\", "b", "e"] {
        let ends: Vec<usize> = (0..2).map(|line| text.line_to_char(line + 1) - 1).collect();
        type_at(&mut pending, &mut text, &ends, key, &table);
    }

    assert_eq!(text.to_string(), "a\\be\nb\\be\n");
    assert_eq!(spans(pending.iter()), [(6, 9), (1, 4)]);
}

#[test]
fn a_replacement_moves_a_cursor_at_its_end_after_the_symbol_and_one_after_it_along() {
    let table = Table::lean();
    let (text, mut pending) = typed(&table, "\\sigma x");
    let due = pending.take_due(&table, true);
    let selection = Selection::new([SelectionRange::point(8)].into_iter().collect(), 0);

    let transaction = transaction(&text, &selection, &replacements(&due, &table)).expect("fits");

    let mut replaced = text.clone();
    transaction.apply(&mut replaced);
    assert_eq!(replaced.to_string(), "σ x");
    assert_eq!(transaction.selection().expect("a selection").primary().head, 3);
}

#[test]
fn a_symbol_with_a_cursor_puts_one_at_its_end_there() {
    let table = Table::lean();
    let (text, pending) = typed(&table, "\\<>");
    let tracked: Vec<Tracked> = pending.iter().cloned().collect();
    let at_end = Selection::new([SelectionRange::point(3)].into_iter().collect(), 0);
    let before = Selection::new([SelectionRange::point(0)].into_iter().collect(), 0);

    let replacements = replacements(&tracked, &table);
    let moved = |selection| {
        let transaction = transaction(&text, &selection, &replacements).expect("fits");
        transaction.selection().expect("a selection").primary().head
    };

    assert_eq!(replacements[0].text, "⟨⟩");
    assert_eq!(moved(at_end), 1);
    assert_eq!(moved(before), 0, "a cursor elsewhere stays where it was");
}

#[test]
fn a_lone_leader_stands_for_nothing_and_stays() {
    let table = Table::lean();
    let (_, pending) = typed(&table, "\\");
    let tracked: Vec<Tracked> = pending.iter().cloned().collect();

    assert!(replacements(&tracked, &table).is_empty());
}

#[test]
fn a_block_on_the_last_char_of_an_abbreviation_lands_on_its_symbol() {
    let table = Table::lean();
    let (text, pending) = typed(&table, "\\alp");
    let tracked: Vec<Tracked> = pending.iter().cloned().collect();
    let block = Selection::new([SelectionRange::new(3, 4)].into_iter().collect(), 0);

    let transaction = transaction(&text, &block, &replacements(&tracked, &table)).expect("fits");

    let range = transaction.selection().expect("a selection").primary();
    assert_eq!((range.anchor, range.head), (0, 1));
}

#[test]
fn an_edit_after_a_version_not_followed_drops_what_was_pending() {
    let table = Table::lean();
    let (text, mut pending) = typed(&table, "\\al");
    let end = text.len_chars();
    let transaction =
        Transaction::change(&text, [(end, end, Some(Tendril::from("p")))].into_iter());

    pending.follow(transaction.changes(), pending.version + 2, Some((origin(), '\\')), &table);

    assert!(pending.is_empty());
}

#[test]
fn a_range_no_longer_holding_what_was_typed_is_left_out_and_the_rest_go_in() {
    let table = Table::lean();
    let (mut text, mut pending) = typed(&table, "\\alp \\bet");
    let due = pending.take(|_| true);
    let replacements = replacements(&due, &table);
    // Behind the tracker's back, so it never followed this.
    text.remove(1..2);
    text.insert(1, "x");

    let transaction = transaction(&text, &Selection::point(0), &replacements).expect("one fits");

    transaction.apply(&mut text);
    assert_eq!(text.to_string(), "\\xlp β");
}
