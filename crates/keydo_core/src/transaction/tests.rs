use super::*;

#[test]
fn update_positions_maps_unsorted_positions_as_map_pos_does() {
    use rand::Rng;
    use rand::SeedableRng;
    use rand::rngs::StdRng;

    let assocs = [
        Assoc::Before,
        Assoc::After,
        Assoc::BeforeSticky,
        Assoc::AfterSticky,
        Assoc::BeforeWord,
        Assoc::AfterWord,
    ];
    let mut rng = StdRng::seed_from_u64(7);
    for round in 0..5_000 {
        let len = rng.random_range(0..12);
        let text: String = (0..len).map(|_| ['a', ' ', 'b'][rng.random_range(0..3)]).collect();
        let rope = Rope::from(text.as_str());
        let mut cuts: Vec<usize> =
            (0..rng.random_range(0..5)).map(|_| rng.random_range(0..=len)).collect();
        cuts.sort_unstable();
        let edits = cuts.chunks(2).map(|cut| {
            let to = *cut.last().unwrap();
            let insert = rng.random_bool(0.6).then(|| Tendril::from("xy"));
            (cut[0], to, insert)
        });
        let edits: Vec<_> = edits.collect();
        let changes = Transaction::change(&rope, edits.iter().cloned()).changes().clone();
        let mut positions: Vec<(usize, Assoc)> = (0..rng.random_range(1..6))
            .map(|_| (rng.random_range(0..=len), assocs[rng.random_range(0..assocs.len())]))
            .collect();
        let expected: Vec<_> = positions.iter().map(|&(pos, a)| changes.map_pos(pos, a)).collect();
        changes.update_positions(positions.iter_mut().map(|(pos, assoc)| (pos, *assoc)));
        let mapped: Vec<_> = positions.iter().map(|&(pos, _)| pos).collect();
        assert_eq!(mapped, expected, "round {round}: {text:?} through {edits:?}");
    }
}

#[test]
fn composition() {
    use Operation::*;

    let a = ChangeSet {
        changes: vec![
            Retain(5),
            Insert(" test!".into()),
            Retain(1),
            Delete(2),
            Insert("abc".into()),
        ],
        len: 8,
        len_after: 15,
    };

    let b = ChangeSet {
        changes: vec![Delete(10), Insert("世orld".into()), Retain(5)],
        len: 15,
        len_after: 10,
    };

    let mut text = Rope::from("hello xz");

    let composed = a.compose(b);
    assert_eq!(composed.len, 8);
    assert!(composed.apply(&mut text));
    assert_eq!(text, "世orld! abc");
}

#[test]
fn composing_a_partial_deletion_splits_inserted_text_at_a_char_boundary() {
    let mut insert = ChangeSet::with_capacity(2);
    insert.insert("界🙂a".into());
    let mut delete = ChangeSet::with_capacity(2);
    delete.delete(1);
    delete.retain(2);

    let mut text = Rope::new();
    assert!(insert.compose(delete).apply(&mut text));
    assert_eq!(text, "🙂a");
}

#[test]
fn invert() {
    use Operation::*;

    let changes = ChangeSet {
        changes: vec![Retain(4), Insert("test".into()), Delete(5), Retain(3)],
        len: 12,
        len_after: 11,
    };

    let doc = Rope::from("世界3 hello xz");
    let revert = changes.invert(&doc);

    let mut doc2 = doc.clone();
    changes.apply(&mut doc2);

    // a revert is different
    assert_ne!(changes, revert);
    assert_ne!(doc, doc2);

    // but inverting a revert will give us the original
    assert_eq!(changes, revert.invert(&doc2));

    // applying a revert gives us back the original
    revert.apply(&mut doc2);
    assert_eq!(doc, doc2);
}

#[test]
fn map_pos() {
    use Operation::*;

    // maps inserts
    let cs = ChangeSet {
        changes: vec![Retain(4), Insert("!!".into()), Retain(4)],
        len: 8,
        len_after: 10,
    };

    assert_eq!(cs.map_pos(0, Assoc::Before), 0); // before insert region
    assert_eq!(cs.map_pos(4, Assoc::Before), 4); // at insert, track before
    assert_eq!(cs.map_pos(4, Assoc::After), 6); // at insert, track after
    assert_eq!(cs.map_pos(5, Assoc::Before), 7); // after insert region

    // maps deletes
    let cs = ChangeSet { changes: vec![Retain(4), Delete(4), Retain(4)], len: 12, len_after: 8 };
    assert_eq!(cs.map_pos(0, Assoc::Before), 0); // at start
    assert_eq!(cs.map_pos(4, Assoc::Before), 4); // before a delete
    assert_eq!(cs.map_pos(5, Assoc::Before), 4); // inside a delete
    assert_eq!(cs.map_pos(5, Assoc::After), 4); // inside a delete

    // stays inbetween replacements
    let cs = ChangeSet {
        changes: vec![Insert("ab".into()), Delete(2), Insert("cd".into()), Delete(2)],
        len: 4,
        len_after: 4,
    };
    assert_eq!(cs.map_pos(2, Assoc::Before), 2);
    assert_eq!(cs.map_pos(2, Assoc::After), 2);
    // unsorted selection
    let cs = ChangeSet {
        changes: vec![Insert("ab".into()), Delete(2), Insert("cd".into()), Delete(2)],
        len: 4,
        len_after: 4,
    };
    let mut positions = [4, 2];
    cs.update_positions(positions.iter_mut().map(|pos| (pos, Assoc::After)));
    assert_eq!(positions, [4, 2]);
    // stays at word boundary
    let cs = ChangeSet {
        changes: vec![
            Retain(2), // <space><space>
            Insert(" ab".into()),
            Retain(2), // cd
            Insert("de ".into()),
        ],
        len: 4,
        len_after: 10,
    };
    assert_eq!(cs.map_pos(2, Assoc::BeforeWord), 3);
    assert_eq!(cs.map_pos(4, Assoc::AfterWord), 9);
    let cs = ChangeSet {
        changes: vec![
            Retain(1), // <space>
            Insert(" b".into()),
            Delete(1), // c
            Retain(1), // d
            Insert("e ".into()),
            Delete(1), // <space>
        ],
        len: 5,
        len_after: 7,
    };
    assert_eq!(cs.map_pos(1, Assoc::BeforeWord), 2);
    assert_eq!(cs.map_pos(3, Assoc::AfterWord), 5);
    let cs = ChangeSet {
        changes: vec![
            Retain(1), // <space>
            Insert("a".into()),
            Delete(2), // <space>b
            Retain(1), // d
            Insert("e".into()),
            Delete(1), // f
            Retain(1), // <space>
        ],
        len: 5,
        len_after: 7,
    };
    assert_eq!(cs.map_pos(2, Assoc::BeforeWord), 1);
    assert_eq!(cs.map_pos(4, Assoc::AfterWord), 4);
}

#[test]
fn transaction_change() {
    let mut doc = Rope::from("hello world!\ntest 123");
    let transaction = Transaction::change(
        &doc,
        // (1, 1, None) is a useless 0-width delete that gets factored out
        vec![(1, 1, None), (6, 11, Some("void".into())), (12, 17, None)].into_iter(),
    );
    transaction.apply(&mut doc);
    assert_eq!(doc, Rope::from_str("hello void! 123"));
}

#[test]
fn changes_iter() {
    let doc = Rope::from("hello world!\ntest 123");
    let changes = vec![(6, 11, Some("void".into())), (12, 17, None)];
    let transaction = Transaction::change(&doc, changes.clone().into_iter());
    assert_eq!(transaction.changes_iter().collect::<Vec<_>>(), changes);
}

#[test]
fn optimized_composition() {
    let mut doc = Rope::from("");
    let mut selection = Selection::point(0);
    let t1 = Transaction::insert(&doc, &selection, Tendril::from("h"));
    t1.apply(&mut doc);
    selection = selection.map(t1.changes());
    let t2 = Transaction::insert(&doc, &selection, Tendril::from("e"));
    t2.apply(&mut doc);
    selection = selection.map(t2.changes());
    let t3 = Transaction::insert(&doc, &selection, Tendril::from("l"));
    t3.apply(&mut doc);
    selection = selection.map(t3.changes());
    let t4 = Transaction::insert(&doc, &selection, Tendril::from("l"));
    t4.apply(&mut doc);
    selection = selection.map(t4.changes());
    let t5 = Transaction::insert(&doc, &selection, Tendril::from("o"));
    t5.apply(&mut doc);

    assert_eq!(doc, Rope::from_str("hello"));

    // changesets as follows:
    // h
    // retain 1, e
    // retain 2, l

    let changes =
        t1.changes.compose(t2.changes).compose(t3.changes).compose(t4.changes).compose(t5.changes);

    use Operation::*;
    assert_eq!(changes.changes, &[Insert("hello".into())]);
    // instead of insert h, insert e, insert l, insert l, insert o
}

#[test]
fn combine_with_empty() {
    let empty = Rope::from("");
    let a = ChangeSet::new(empty.slice(..));

    let mut b = ChangeSet::new(empty.slice(..));
    b.insert("a".into());

    let changes = a.compose(b);

    use Operation::*;
    assert_eq!(changes.changes, &[Insert("a".into())]);
}

#[test]
fn combine_with_utf8() {
    const TEST_CASE: &str = "Hello, これはヘリックスエディターです！";

    let empty = Rope::from("");
    let a = ChangeSet::new(empty.slice(..));

    let mut b = ChangeSet::new(empty.slice(..));
    b.insert(TEST_CASE.into());

    let changes = a.compose(b);

    use Operation::*;
    assert_eq!(changes.changes, &[Insert(TEST_CASE.into())]);
    assert_eq!(changes.len_after, TEST_CASE.chars().count());
}
