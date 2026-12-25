use ropey::Rope;

use super::*;
use crate::Tendril;
use crate::transaction::Transaction;

fn changeset(doc: &Rope, from: usize, to: usize, text: &str) -> ChangeSet {
    let insert = (!text.is_empty()).then(|| Tendril::from(text));
    Transaction::change(doc, [(from, to, insert)].into_iter()).changes().clone()
}

#[test]
fn a_point_whose_ends_would_cross_stays_a_point_at_its_start() {
    let document = Rope::from("hello world");
    let changes = changeset(&document, 5, 5, "abc");
    let opts = MarkOptions::default();

    assert_eq!(changes.map_pos(5, opts.start_assoc), 8);
    assert_eq!(changes.map_pos(5, opts.end_assoc), 5, "endpoints really do cross");

    assert_eq!(map_range(&changes, Range { start: 5, end: 5 }, opts), Range { start: 8, end: 8 });
}

#[test]
fn a_point_leaning_out_at_both_ends_grows_with_what_is_typed_at_it() {
    let document = Rope::from("hello world");
    let changes = changeset(&document, 5, 5, "abc");
    let opts = MarkOptions {
        start_assoc: Assoc::Before,
        end_assoc: Assoc::After,
        ..MarkOptions::default()
    };

    assert_eq!(map_range(&changes, Range { start: 5, end: 5 }, opts), Range { start: 5, end: 8 });
}

#[test]
fn a_replacement_spanning_a_range_is_clamped() {
    let document = Rope::from("0123456789abcdef");
    let changes = changeset(&document, 4, 10, "xyz");
    let opts = MarkOptions::default();

    assert!(
        changes.map_pos(5, opts.start_assoc) > changes.map_pos(7, opts.end_assoc),
        "endpoints really do cross"
    );

    let mapped = map_range(&changes, Range { start: 5, end: 7 }, opts);
    assert!(mapped.start <= mapped.end);
}

#[test]
fn ids_are_unique_and_reservation_is_contiguous() {
    let first = MarkId::next();
    let block: Vec<_> = MarkId::reserve(3).collect();
    let after = MarkId::next();

    assert_eq!(block.len(), 3);
    assert!(block.iter().all(|id| *id != first && *id != after));
    assert!(block.windows(2).all(|pair| pair[0] < pair[1]));
}
