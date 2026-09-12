//! Every namespace's marks for one buffer.

use std::any::Any;
use std::any::TypeId;

use ahash::AHashMap;

use super::Mark;
use super::MarkId;
use super::MarkNamespace;
use super::NamespaceId;
use super::SalvageEntry;
use super::tree::MarkTree;
use crate::transaction::ChangeSet;

/// Payload-erased operations: everything the store does without naming `P`.
trait AnyMarkTree: Send + Sync {
    fn apply(&mut self, changes: &ChangeSet, salvage: &mut Vec<SalvageEntry>);
    fn restore(&mut self, salvage: &[SalvageEntry]);
    fn get(&self, id: MarkId) -> Option<Mark>;
    fn len(&self) -> usize;
    fn clear(&mut self);
    fn as_any(&self) -> &dyn Any;
    fn as_any_mut(&mut self) -> &mut dyn Any;
}

impl<P: Send + Sync + 'static> AnyMarkTree for MarkTree<P> {
    fn apply(&mut self, changes: &ChangeSet, salvage: &mut Vec<SalvageEntry>) {
        MarkTree::apply(self, changes, salvage);
    }

    fn restore(&mut self, salvage: &[SalvageEntry]) {
        MarkTree::restore(self, salvage);
    }

    fn get(&self, id: MarkId) -> Option<Mark> {
        MarkTree::get(self, id)
    }

    fn len(&self) -> usize {
        MarkTree::len(self)
    }

    fn clear(&mut self) {
        MarkTree::clear(self);
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

struct Namespace {
    id: NamespaceId,
    name: &'static str,
    tree: Box<dyn AnyMarkTree>,
}

#[derive(Default)]
pub struct MarkStore {
    namespaces: AHashMap<TypeId, Namespace>,
    /// Monotonic: deriving the next id from the map's length would hand a live namespace's
    /// id to the next registration after a drop.
    next_namespace: u16,
}

impl MarkStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn get<N: MarkNamespace>(&self) -> Option<&MarkTree<N::Payload>> {
        let namespace = self.namespaces.get(&TypeId::of::<N>())?;
        namespace.tree.as_any().downcast_ref::<MarkTree<N::Payload>>()
    }

    /// The namespace's tree, created on first use.
    pub fn get_mut<N: MarkNamespace>(&mut self) -> &mut MarkTree<N::Payload> {
        let key = TypeId::of::<N>();
        if !self.namespaces.contains_key(&key) {
            let id = self.allocate_namespace();
            self.namespaces.insert(
                key,
                Namespace {
                    id,
                    name: N::NAME,
                    tree: Box::new(MarkTree::<N::Payload>::new(N::defaults())),
                },
            );
        }
        self.namespaces
            .get_mut(&key)
            .expect("just inserted")
            .tree
            .as_any_mut()
            .downcast_mut::<MarkTree<N::Payload>>()
            .expect("the entry is keyed by TypeId::of::<N>, so it holds N's tree")
    }

    /// Drop a namespace and its marks. Re-registering `N` starts empty, and ids are never
    /// reused, so ids handed out before the drop stay dead.
    pub fn drop_namespace<N: MarkNamespace>(&mut self) -> bool {
        self.namespaces.remove(&TypeId::of::<N>()).is_some()
    }

    /// Resolve an id without naming its namespace. Yields *where*, never *what*: the payload
    /// cannot be typed without the namespace. Returns `None` for an id minted elsewhere.
    ///
    /// Ids carry no namespace tag, so this scans every namespace with one hash lookup each.
    pub fn resolve(&self, id: MarkId) -> Option<Mark> {
        self.namespaces.values().find_map(|namespace| namespace.tree.get(id))
    }

    fn allocate_namespace(&mut self) -> NamespaceId {
        self.next_namespace =
            self.next_namespace.checked_add(1).expect("too many mark namespaces in one buffer");
        NamespaceId::new(self.next_namespace)
    }

    /// Attribution for listings and caps.
    pub fn namespaces(&self) -> impl Iterator<Item = (NamespaceId, &'static str, usize)> + '_ {
        self.namespaces.values().map(|ns| (ns.id, ns.name, ns.tree.len()))
    }

    pub fn len(&self) -> usize {
        self.namespaces.values().map(|ns| ns.tree.len()).sum()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Drop every mark in every namespace. A rope replaced wholesale leaves no changeset to
    /// map marks through, so they cannot be carried across it.
    pub(crate) fn clear_all(&mut self) {
        for namespace in self.namespaces.values_mut() {
            namespace.tree.clear();
        }
    }

    /// Map every mark through `changes`, returning salvage for the marks whose mapping was
    /// lossy.
    pub(crate) fn apply(&mut self, changes: &ChangeSet) -> Vec<SalvageEntry> {
        let mut salvage = Vec::new();
        for namespace in self.namespaces.values_mut() {
            namespace.tree.apply(changes, &mut salvage);
        }
        salvage
    }

    pub(crate) fn restore(&mut self, salvage: &[SalvageEntry]) {
        for namespace in self.namespaces.values_mut() {
            namespace.tree.restore(salvage);
        }
    }
}

impl std::fmt::Debug for MarkStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut list = f.debug_struct("MarkStore");
        for namespace in self.namespaces.values() {
            list.field(namespace.name, &namespace.tree.len());
        }
        list.finish()
    }
}

#[cfg(test)]
mod tests {
    use keydo_stdx::range::Range;
    use ropey::Rope;

    use super::*;
    use crate::Tendril;
    use crate::mark::MarkOptions;
    use crate::mark::SalvageEntry;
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
                MarkOptions { undo_restore: false, ..MarkOptions::default() }
            }
        }

        let document = Rope::from("0123456789");
        let mut store = MarkStore::new();
        store.get_mut::<Greedy>().insert(Range { start: 3, end: 6 }, 0);
        store.get_mut::<Diagnostics>().insert(Range { start: 3, end: 6 }, 0);

        let changes = Transaction::change(&document, [(2, 8, None)].into_iter()).changes().clone();
        let salvage = store.apply(&changes);

        assert_eq!(salvage.len(), 1, "only the namespace that opted in is salvaged");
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
        let bookmark =
            store.get_mut::<Bookmarks>().insert(Range { start: 7, end: 7 }, "x".to_string());

        let changes =
            Transaction::change(&document, [(0, 0, Some(Tendril::from("ab")))].into_iter())
                .changes()
                .clone();
        assert!(store.apply(&changes).is_empty(), "a pure insertion loses nothing");

        assert_eq!(store.resolve(diagnostic).unwrap().range, Range { start: 8, end: 10 });
        assert_eq!(store.resolve(bookmark).unwrap().range, Range { start: 9, end: 9 });
    }

    #[test]
    fn clear_all_drops_every_mark_but_keeps_the_namespaces() {
        let mut store = MarkStore::new();
        store.get_mut::<Diagnostics>().insert(Range { start: 0, end: 1 }, 0);
        store.get_mut::<Bookmarks>().insert(Range { start: 0, end: 1 }, "x".to_string());
        assert_eq!(store.len(), 2);

        store.clear_all();
        assert_eq!(store.len(), 0);
        assert_eq!(store.namespaces().count(), 2);
    }

    #[test]
    fn a_stale_generation_is_skipped() {
        let mut store = MarkStore::new();
        let id = store.get_mut::<Diagnostics>().insert(Range { start: 3, end: 6 }, 0);

        store.restore(&[SalvageEntry { id, range: Range { start: 0, end: 1 }, generation: 99 }]);

        assert_eq!(store.resolve(id).unwrap().range, Range { start: 3, end: 6 });
    }
}
