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

#[test]
fn a_later_edits_salvage_is_taken_back_to_before_the_revision() {
    // The revision typed `XYZ` over `ab`.
    let inversion = changeset(&Rope::from("XYZ"), 0, 3, "ab");
    let entry = |id, start, end, when_erased| SalvageEntry {
        id,
        range: Range { start, end },
        opts: MarkOptions::new().with_when_erased(when_erased),
        hidden: false,
        generation: 0,
    };
    let [held, point, hides, keeps] = [(); 4].map(|()| MarkId::next());
    let mut salvage = RevisionSalvage {
        undo: vec![entry(held, 0, 1, WhenErased::Hide)],
        redo: vec![entry(held, 0, 3, WhenErased::Hide)],
    };

    let later = vec![
        entry(held, 2, 3, WhenErased::Hide),
        entry(point, 1, 1, WhenErased::Hide),
        entry(hides, 0, 3, WhenErased::Hide),
        entry(keeps, 0, 3, WhenErased::Keep),
        // Placed again since the first edit, so what is held for it no longer applies.
        SalvageEntry { generation: 1, ..entry(held, 0, 3, WhenErased::Keep) },
    ];
    salvage.fold(later, &inversion);

    assert!(salvage.redo.is_empty());
    let undo: Vec<_> = salvage.undo.iter().map(|entry| (entry.id, entry.hidden)).collect();
    assert_eq!(undo, [(held, false), (point, false), (hides, true), (keeps, false), (held, false)]);
    assert_eq!(salvage.undo[0].range, Range { start: 0, end: 1 }, "as before the first edit");
    let point = salvage.undo[1].range;
    assert_eq!(point.start, point.end, "a point does not grow over the text that comes back");
}

#[test]
fn a_later_edits_salvage_is_taken_back_by_the_marks_own_gravities() {
    let inversion = changeset(&Rope::from("aXb"), 1, 1, "cd");
    let entry = |start_assoc, end_assoc| SalvageEntry {
        id: MarkId::next(),
        range: Range { start: 1, end: 1 },
        opts: MarkOptions { start_assoc, end_assoc, ..MarkOptions::new() },
        hidden: false,
        generation: 0,
    };
    let mut salvage = RevisionSalvage::default();

    let later = vec![entry(Assoc::Before, Assoc::After), entry(Assoc::After, Assoc::Before)];
    salvage.fold(later, &inversion);

    let ranges: Vec<_> = salvage.undo.iter().map(|entry| entry.range).collect();
    assert_eq!(ranges, [Range { start: 1, end: 3 }, Range { start: 3, end: 3 }]);
}
