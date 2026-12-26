use keydo_stdx::range::Range;
use ropey::Rope;

use super::*;
use crate::Tendril;
use crate::mark::MarkOptions;
use crate::mark::SalvageEntry;
use crate::mark::WhenErased;
use crate::transaction::Transaction;

struct Diagnostics;

impl MarkNamespace for Diagnostics {
    const NAME: &'static str = "test.diagnostics";
    type Payload = u32;
}

struct Bookmarks;

impl MarkNamespace for Bookmarks {
    const NAME: &'static str = "test.bookmarks";
    type Payload = String;
}

#[test]
fn namespaces_are_isolated() {
    let mut store = MarkStore::new();
    let diagnostic = store.get_mut::<Diagnostics>().insert(Range { start: 4, end: 9 }, 7);
    let bookmark =
        store.get_mut::<Bookmarks>().insert(Range { start: 1, end: 1 }, "home".to_string());

    assert_eq!(store.resolve(diagnostic).unwrap().range, Range { start: 4, end: 9 });
    assert_eq!(store.resolve(bookmark).unwrap().range, Range { start: 1, end: 1 });
    assert_eq!(store.get::<Diagnostics>().unwrap().payload(diagnostic), Some(&7));
    assert!(store.get::<Diagnostics>().unwrap().get(bookmark).is_none());

    let names: Vec<_> = store.namespaces().map(|(_, name, len)| (name, len)).collect();
    assert!(names.contains(&("test.diagnostics", 1)));
    assert!(names.contains(&("test.bookmarks", 1)));
}

#[test]
fn a_namespace_declares_the_options_insert_uses() {
    struct Greedy;
    impl MarkNamespace for Greedy {
        const NAME: &'static str = "test.greedy";
        type Payload = u32;
        fn defaults() -> MarkOptions {
            MarkOptions::new().with_when_erased(WhenErased::Remove)
        }
    }

    let document = Rope::from("0123456789");
    let mut store = MarkStore::new();
    store.get_mut::<Greedy>().insert(Range { start: 3, end: 6 }, 0);
    store.get_mut::<Diagnostics>().insert(Range { start: 3, end: 6 }, 0);

    let changes = Transaction::change(&document, [(2, 8, None)].into_iter()).changes().clone();
    let salvage = store.apply(&changes);

    assert_eq!(salvage.len(), 1, "a mark that undo does not bring back is not salvaged");
}

#[test]
fn the_store_counts_a_hidden_mark_but_does_not_resolve_it() {
    let document = Rope::from("0123456789");
    let mut store = MarkStore::new();
    let opts = MarkOptions::new().with_when_erased(WhenErased::Hide);
    let range = Range { start: 3, end: 6 };
    let id = store.get_mut::<Diagnostics>().insert_with(range, opts, 0);

    store.apply(Transaction::change(&document, [(2, 8, None)].into_iter()).changes());

    assert!(store.resolve(id).is_none());
    assert_eq!(store.namespaces().map(|(_, _, held)| held).sum::<usize>(), 1);
}

#[test]
fn a_foreign_id_does_not_resolve() {
    let mut owner = MarkStore::new();
    let id = owner.get_mut::<Diagnostics>().insert(Range { start: 2, end: 5 }, 0);

    let mut other = MarkStore::new();
    other.get_mut::<Diagnostics>().insert(Range { start: 2, end: 5 }, 0);

    assert!(
        other.resolve(id).is_none(),
        "process-global ids keep marks from colliding across buffers"
    );
}

#[test]
fn dropping_a_namespace_does_not_reissue_ids() {
    let mut store = MarkStore::new();
    let first = store.get_mut::<Diagnostics>().insert(Range { start: 0, end: 1 }, 0);
    store.drop_namespace::<Diagnostics>();
    let second = store.get_mut::<Diagnostics>().insert(Range { start: 0, end: 1 }, 0);

    assert_ne!(first, second);
    assert!(store.get::<Diagnostics>().unwrap().get(first).is_none());
}

#[test]
fn a_dropped_namespace_does_not_release_its_id() {
    let mut store = MarkStore::new();
    store.get_mut::<Diagnostics>();
    store.get_mut::<Bookmarks>();
    store.drop_namespace::<Diagnostics>();

    struct Third;
    impl MarkNamespace for Third {
        const NAME: &'static str = "test.third";
        type Payload = u32;
    }
    store.get_mut::<Third>();

    let ids: Vec<_> = store.namespaces().map(|(id, _, _)| id).collect();
    assert_eq!(ids.len(), 2);
    assert_ne!(ids[0], ids[1], "the new namespace reused a live namespace's id");
}

#[test]
fn the_store_splices_every_namespace() {
    let document = Rope::from("0123456789");
    let mut store = MarkStore::new();
    let diagnostic = store.get_mut::<Diagnostics>().insert(Range { start: 6, end: 8 }, 0);
    let bookmark = store.get_mut::<Bookmarks>().insert(Range { start: 7, end: 7 }, "x".to_string());

    let changes = Transaction::change(&document, [(0, 0, Some(Tendril::from("ab")))].into_iter())
        .changes()
        .clone();
    assert!(store.apply(&changes).is_empty(), "a pure insertion loses nothing");

    assert_eq!(store.resolve(diagnostic).unwrap().range, Range { start: 8, end: 10 });
    assert_eq!(store.resolve(bookmark).unwrap().range, Range { start: 9, end: 9 });
}

#[test]
fn a_stale_generation_is_skipped() {
    let mut store = MarkStore::new();
    let id = store.get_mut::<Diagnostics>().insert(Range { start: 3, end: 6 }, 0);

    store.restore(&[SalvageEntry {
        id,
        range: Range { start: 0, end: 1 },
        opts: MarkOptions::new(),
        hidden: false,
        generation: 99,
    }]);

    assert_eq!(store.resolve(id).unwrap().range, Range { start: 3, end: 6 });
}
