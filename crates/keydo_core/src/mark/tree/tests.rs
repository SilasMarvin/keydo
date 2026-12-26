use rand::Rng;
use rand::SeedableRng;
use rand::rngs::StdRng;
use ropey::Rope;

use super::*;
use crate::Tendril;
use crate::mark::map_range;
use crate::transaction::Assoc;
use crate::transaction::Transaction;

const ASSOCS: [Assoc; 6] = [
    Assoc::Before,
    Assoc::After,
    Assoc::AfterWord,
    Assoc::BeforeWord,
    Assoc::BeforeSticky,
    Assoc::AfterSticky,
];

fn doc(len: usize) -> Rope {
    let text: String = (0..len)
        .map(|i| match i % 7 {
            0 => ' ',
            1 => '\n',
            n => (b'a' + n as u8) as char,
        })
        .collect();
    Rope::from(text)
}

/// A random changeset over `doc`, with non-overlapping edits in ascending order.
fn random_changes(rng: &mut StdRng, doc: &Rope, max_edits: usize) -> ChangeSet {
    let len = doc.len_chars();
    let mut edits: Vec<(usize, usize, Option<Tendril>)> = Vec::new();
    let mut cursor = 0;
    for _ in 0..rng.random_range(1..=max_edits) {
        if cursor >= len {
            break;
        }
        let from = rng.random_range(cursor..=len);
        let to = rng.random_range(from..=len.min(from + 12));
        let insert = match rng.random_range(0..4) {
            0 => None,
            n => Some(Tendril::from(
                (0..rng.random_range(1..=n * 3))
                    .map(|i| if i % 3 == 0 { ' ' } else { 'x' })
                    .collect::<String>(),
            )),
        };
        if insert.is_none() && from == to {
            continue;
        }
        edits.push((from, to, insert));
        cursor = to + 1;
    }
    Transaction::change(doc, edits.into_iter()).changes().clone()
}

fn erase(doc: &Rope, from: usize, to: usize) -> Transaction {
    Transaction::change(doc, [(from, to, None)].into_iter())
}

#[test]
fn splice_agrees_with_mapping_every_mark_directly() {
    let mut rng = StdRng::seed_from_u64(0x5911CE);
    for round in 0..300 {
        let document = doc(rng.random_range(4..200));
        let len = document.len_chars();

        let mut tree = MarkTree::<u32>::new("test", MarkOptions::default());
        let mut planted = Vec::new();
        for i in 0..rng.random_range(1..40) {
            let start = rng.random_range(0..=len);
            let range = Range { start, end: rng.random_range(start..=len) };
            let opts = MarkOptions {
                start_assoc: ASSOCS[rng.random_range(0..ASSOCS.len())],
                end_assoc: ASSOCS[rng.random_range(0..ASSOCS.len())],
                ..MarkOptions::default()
            };
            planted.push((tree.insert_with(range, opts, i), range, opts));
        }
        tree.check_invariants();

        let changes = random_changes(&mut rng, &document, 4);
        tree.apply(&changes, &mut Vec::new());
        tree.check_invariants();

        for (id, range, opts) in &planted {
            let expected = map_range(&changes, *range, *opts);
            let actual = tree.get(*id).expect("nothing is dropped here").range;
            assert_eq!(actual, expected, "round {round}: {range:?} with {opts:?} diverged");
        }
    }
}

#[test]
fn splice_keeps_marks_sorted_and_in_bounds() {
    let mut rng = StdRng::seed_from_u64(0xB0072);
    for _ in 0..200 {
        let mut document = doc(rng.random_range(4..300));
        let len = document.len_chars();
        let mut tree = MarkTree::<u32>::new("test", MarkOptions::default());
        for i in 0..rng.random_range(1..120) {
            let start = rng.random_range(0..=len);
            tree.insert(Range { start, end: rng.random_range(start..=len) }, i);
        }
        tree.check_invariants();

        // The rope advances with the marks: a changeset is only valid against the
        // document version its positions were measured on.
        for _ in 0..5 {
            let changes = random_changes(&mut rng, &document, 3);
            tree.apply(&changes, &mut Vec::new());
            assert!(changes.apply(&mut document));
            tree.check_invariants();
        }

        let all: Vec<_> = tree.iter().collect();
        for pair in all.windows(2) {
            assert!(pair[0].range.start <= pair[1].range.start, "iteration is out of order");
        }
    }
}

#[test]
fn salvage_restores_marks_across_undo() {
    let document = Rope::from("fn main() { println!(\"hi\"); }");
    let mut tree = MarkTree::<u32>::new("test", MarkOptions::default());
    let inside = tree.insert(Range { start: 12, end: 26 }, 1);
    let after = tree.insert(Range { start: 27, end: 29 }, 2);
    let before = tree.insert(Range { start: 0, end: 2 }, 3);

    let forward = erase(&document, 12, 26);
    let inverted = forward.invert(&document);

    let mut salvage = Vec::new();
    tree.apply(forward.changes(), &mut salvage);
    tree.check_invariants();
    assert_eq!(salvage.len(), 1, "only the mark inside the deletion is lossy");
    assert_eq!(salvage[0].id, inside);

    tree.apply(inverted.changes(), &mut Vec::new());
    tree.restore(&salvage);
    tree.check_invariants();

    assert_eq!(tree.get(inside).unwrap().range, Range { start: 12, end: 26 });
    assert_eq!(tree.get(after).unwrap().range, Range { start: 27, end: 29 });
    assert_eq!(tree.get(before).unwrap().range, Range { start: 0, end: 2 });
}

#[test]
fn salvage_round_trips_over_random_edits() {
    let mut rng = StdRng::seed_from_u64(0x5A17);
    for _ in 0..400 {
        let document = doc(rng.random_range(20..200));
        let len = document.len_chars();
        let changes = random_changes(&mut rng, &document, 3);

        // Endpoints that coincide with an edit boundary are the interesting ones: they
        // move under one gravity and stay under the other.
        let mut anchors: Vec<usize> = vec![0, len];
        for (from, to, _) in changes.changes_iter() {
            anchors.push(from);
            anchors.push(to);
        }

        let mut tree = MarkTree::<u32>::new("test", MarkOptions::default());
        let mut planted = Vec::new();
        for i in 0..rng.random_range(1..30) {
            let pick = |rng: &mut StdRng| {
                if rng.random_range(0..2) == 0 {
                    anchors[rng.random_range(0..anchors.len())]
                } else {
                    rng.random_range(0..=len)
                }
            };
            let a = pick(&mut rng);
            let b = pick(&mut rng);
            let range = Range { start: a.min(b), end: a.max(b) };
            let opts = MarkOptions {
                start_assoc: ASSOCS[rng.random_range(0..ASSOCS.len())],
                end_assoc: ASSOCS[rng.random_range(0..ASSOCS.len())],
                ..MarkOptions::default()
            };
            planted.push((tree.insert_with(range, opts, i), range));
        }

        let forward = Transaction::from(changes);
        let inverted = forward.invert(&document);

        let mut salvage = Vec::new();
        tree.apply(forward.changes(), &mut salvage);
        tree.check_invariants();

        tree.apply(inverted.changes(), &mut Vec::new());
        tree.restore(&salvage);
        tree.check_invariants();

        for (id, range) in planted {
            assert_eq!(
                tree.get(id).expect("marks survive here").range,
                range,
                "undo did not put the mark back"
            );
        }
    }
}

#[test]
fn a_mark_on_a_deletion_boundary_is_salvaged() {
    // Endpoints sitting exactly on `from` or `to` are still moved by the deletion, so
    // they have to be salvaged like any interior endpoint.
    let document = Rope::from("0123456789abcdefghij");

    for (start, end) in [(10, 10), (15, 15), (15, 18), (5, 10)] {
        let mut tree = MarkTree::<u32>::new("test", MarkOptions::default());
        let id = tree.insert(Range { start, end }, 0);

        let forward = erase(&document, 10, 15);
        let inverted = forward.invert(&document);

        let mut salvage = Vec::new();
        tree.apply(forward.changes(), &mut salvage);
        tree.apply(inverted.changes(), &mut Vec::new());
        tree.restore(&salvage);

        assert_eq!(
            tree.get(id).unwrap().range,
            Range { start, end },
            "mark {start}..{end} on the boundary of a deletion of 10..15"
        );
    }
}

#[test]
fn a_deliberate_relocate_beats_salvage() {
    let document = Rope::from("0123456789");
    let mut tree = MarkTree::<u32>::new("test", MarkOptions::default());
    let id = tree.insert(Range { start: 3, end: 6 }, 0);

    let forward = erase(&document, 2, 8);
    let inverted = forward.invert(&document);

    let mut salvage = Vec::new();
    tree.apply(forward.changes(), &mut salvage);
    assert_eq!(salvage.len(), 1);

    tree.relocate(id, Range { start: 0, end: 1 });
    tree.apply(inverted.changes(), &mut Vec::new());
    tree.restore(&salvage);

    assert_eq!(
        tree.get(id).unwrap().range,
        Range { start: 0, end: 1 },
        "the owner's explicit placement wins over a stale salvage entry"
    );
}

#[test]
fn a_removed_mark_is_not_resurrected() {
    let document = Rope::from("0123456789");
    let mut tree = MarkTree::<u32>::new("test", MarkOptions::default());
    let id = tree.insert(Range { start: 3, end: 6 }, 0);

    let forward = erase(&document, 2, 8);
    let inverted = forward.invert(&document);

    let mut salvage = Vec::new();
    tree.apply(forward.changes(), &mut salvage);
    tree.remove(id);
    tree.apply(inverted.changes(), &mut Vec::new());
    tree.restore(&salvage);

    assert!(tree.get(id).is_none(), "restore must not revive a deliberately removed mark");
    tree.check_invariants();
}

/// A mark over `3..6` of ten characters once `from..to` is replaced with `insert`.
fn replaced(
    opts: MarkOptions,
    (from, to, insert): (usize, usize, &str),
) -> (MarkTree<u32>, MarkId) {
    let document = Rope::from("0123456789");
    let mut tree = MarkTree::<u32>::new("test", MarkOptions::default());
    let id = tree.insert_with(Range { start: 3, end: 6 }, opts, 7);
    let insert = (!insert.is_empty()).then(|| insert.into());
    let changes = Transaction::change(&document, [(from, to, insert)].into_iter());
    tree.apply(changes.changes(), &mut Vec::new());
    tree.check_invariants();
    (tree, id)
}

#[test]
fn erasing_a_marks_text_does_what_its_options_say_whatever_its_gravity() {
    for edit in [(2, 8, ""), (3, 6, ""), (2, 8, "ab cd"), (3, 8, "ab"), (2, 6, "ab"), (3, 6, "ab")]
    {
        for start_assoc in ASSOCS {
            for end_assoc in ASSOCS {
                let opts = MarkOptions { start_assoc, end_assoc, ..MarkOptions::default() };
                let after = |when_erased| replaced(opts.with_when_erased(when_erased), edit);
                let label = format!("{edit:?} {opts:?}");

                let (tree, id) = after(WhenErased::Keep);
                let mark = tree.get(id).expect(&label);
                assert!(mark.is_point() || !edit.2.is_empty(), "{label}");
                let (tree, id) = after(WhenErased::Hide);
                assert!(tree.get(id).is_none() && tree.is_hidden(id), "{label}");
                let (tree, id) = after(WhenErased::Remove);
                assert!(!tree.is_hidden(id) && tree.payload(id).is_none(), "{label}");
            }
        }
    }
}

#[test]
fn a_mark_is_not_erased_while_any_of_its_text_is_left() {
    for edit in [(2, 5, "ab"), (4, 8, "ab"), (4, 5, ""), (3, 3, "ab"), (6, 6, "ab")] {
        for when_erased in [WhenErased::Hide, WhenErased::Remove] {
            let (tree, id) = replaced(MarkOptions::new().with_when_erased(when_erased), edit);
            assert!(tree.get(id).is_some(), "{edit:?}");
        }
    }
}

#[test]
fn a_point_is_never_erased() {
    let document = Rope::from("0123456789");
    let mut tree = MarkTree::<u32>::new("test", MarkOptions::default());
    let opts = MarkOptions::new().with_when_erased(WhenErased::Hide);
    let id = tree.insert_with(Range { start: 5, end: 5 }, opts, 0);

    tree.apply(erase(&document, 2, 8).changes(), &mut Vec::new());

    let mark = tree.get(id).expect("a point has no text to lose, so it only moves");
    assert_eq!(mark.range, Range { start: 2, end: 2 });
}

#[test]
fn no_query_yields_a_hidden_mark() {
    let (mut tree, id) =
        replaced(MarkOptions::new().with_when_erased(WhenErased::Hide), (3, 6, ""));
    let shown = tree.insert(Range { start: 3, end: 3 }, 8);
    let everything = Range { start: 0, end: 7 };

    let ids = |marks: &mut dyn Iterator<Item = Mark>| marks.map(|mark| mark.id).collect::<Vec<_>>();
    assert_eq!(ids(&mut tree.iter()), [shown]);
    assert_eq!(ids(&mut tree.overlapping(everything)), [shown]);
    assert_eq!(tree.overlapping_with(everything).map(|(_, payload)| *payload).sum::<u32>(), 8);
    assert_eq!(ids(&mut tree.at(3)), [shown]);
    assert_eq!(tree.next_from(2).map(|mark| mark.id), Some(shown));
    assert_eq!(tree.prev_from(4).map(|mark| mark.id), Some(shown));
    assert_eq!(tree.len(), 1);

    tree.remove(shown);
    assert!(tree.is_empty() && tree.next_from(2).is_none() && tree.prev_from(4).is_none());
    assert_eq!(tree.payload(id), Some(&7), "its owner can still reach it");
    tree.retain(|_, payload| *payload != 7);
    assert!(!tree.is_hidden(id));
    tree.check_invariants();
}

#[test]
fn a_cleared_tree_hides_nothing() {
    let (mut tree, _) = replaced(MarkOptions::new().with_when_erased(WhenErased::Hide), (3, 6, ""));

    tree.clear();

    tree.check_invariants();
    tree.insert(Range { start: 0, end: 1 }, 0);
    assert_eq!(tree.len(), 1);
}

#[test]
fn placing_a_hidden_mark_or_telling_it_not_to_hide_shows_it() {
    let hide = MarkOptions::new().with_when_erased(WhenErased::Hide);

    let (mut tree, id) = replaced(hide, (3, 6, ""));
    assert!(tree.relocate(id, Range { start: 1, end: 2 }));
    assert_eq!(tree.get(id).map(|mark| mark.range), Some(Range { start: 1, end: 2 }));
    tree.check_invariants();

    let (mut tree, id) = replaced(hide, (3, 6, ""));
    assert!(tree.set_options(id, hide));
    assert!(tree.is_hidden(id), "it still hides");
    assert!(tree.set_options(id, MarkOptions::new()));
    assert_eq!(tree.get(id).map(|mark| mark.range), Some(Range { start: 3, end: 3 }));
    tree.check_invariants();
}

#[test]
fn overlapping_is_half_open() {
    let mut tree = MarkTree::<u32>::new("test", MarkOptions::default());
    let at_start = tree.insert(Range { start: 10, end: 10 }, 0);
    let at_end = tree.insert(Range { start: 20, end: 20 }, 1);
    let spanning = tree.insert(Range { start: 5, end: 15 }, 2);
    let outside = tree.insert(Range { start: 30, end: 40 }, 3);

    let found: Vec<_> =
        tree.overlapping(Range { start: 10, end: 20 }).map(|mark| mark.id).collect();
    assert!(found.contains(&at_start), "a point at the start is included");
    assert!(!found.contains(&at_end), "a point at the end is not");
    assert!(found.contains(&spanning));
    assert!(!found.contains(&outside));
}

#[test]
fn at_includes_points_and_containing_ranges() {
    let mut tree = MarkTree::<u32>::new("test", MarkOptions::default());
    let point = tree.insert(Range { start: 10, end: 10 }, 0);
    let containing = tree.insert(Range { start: 5, end: 15 }, 1);
    let ending_here = tree.insert(Range { start: 0, end: 10 }, 2);

    let found: Vec<_> = tree.at(10).map(|mark| mark.id).collect();
    assert!(found.contains(&point));
    assert!(found.contains(&containing));
    assert!(!found.contains(&ending_here), "a half-open range does not contain its end");
}

#[test]
fn stepping_walks_document_order() {
    let mut tree = MarkTree::<u32>::new("test", MarkOptions::default());
    for start in [5usize, 12, 19, 40, 41] {
        tree.insert(Range { start, end: start + 2 }, start as u32);
    }

    assert_eq!(tree.next_from(0).unwrap().range.start, 5);
    assert_eq!(tree.next_from(12).unwrap().range.start, 19);
    assert_eq!(tree.next_from(41), None);
    assert_eq!(tree.prev_from(40).unwrap().range.start, 19);
    assert_eq!(tree.prev_from(5), None);
}

#[test]
fn stepping_survives_a_split() {
    let mut tree = MarkTree::<u32>::new("test", MarkOptions::default());
    for i in 0..500u32 {
        tree.insert(Range { start: i as usize * 3, end: i as usize * 3 + 1 }, i);
    }
    tree.check_invariants();

    assert_eq!(tree.next_from(0).unwrap().range.start, 3);
    assert_eq!(tree.prev_from(1497).unwrap().range.start, 1494);
    assert_eq!(tree.len(), 500);
}

#[test]
fn bulk_load_and_incremental_insert_agree() {
    let ranges: Vec<Range> = (0..300).map(|i| Range { start: i * 4, end: i * 4 + 2 }).collect();

    let mut incremental = MarkTree::<u32>::new("test", MarkOptions::default());
    for (i, range) in ranges.iter().enumerate() {
        incremental.insert(*range, i as u32);
    }
    incremental.check_invariants();

    let mut bulk = MarkTree::<u32>::new("test", MarkOptions::default());
    bulk.replace_all(ranges.iter().enumerate().map(|(i, range)| (*range, i as u32)));
    bulk.check_invariants();

    let a: Vec<_> = incremental.iter().map(|mark| mark.range).collect();
    let b: Vec<_> = bulk.iter().map(|mark| mark.range).collect();
    assert_eq!(a, b);
    assert_eq!(incremental.len(), bulk.len());
}

#[test]
fn removal_keeps_the_tree_consistent() {
    let mut rng = StdRng::seed_from_u64(0xDEAD);
    let mut tree = MarkTree::<u32>::new("test", MarkOptions::default());
    let mut ids: Vec<_> = (0..400u32)
        .map(|i| tree.insert(Range { start: i as usize * 2, end: i as usize * 2 + 1 }, i))
        .collect();
    tree.check_invariants();

    while !ids.is_empty() {
        let id = ids.swap_remove(rng.random_range(0..ids.len()));
        assert!(tree.remove(id).is_some());
        if ids.len() % 37 == 0 {
            tree.check_invariants();
        }
    }
    tree.check_invariants();
    assert_eq!(tree.len(), 0);
}
