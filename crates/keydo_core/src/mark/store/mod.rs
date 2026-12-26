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
    fn held(&self) -> usize;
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

    fn held(&self) -> usize {
        MarkTree::held(self)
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
    /// The length, in chars, of the buffer's text when it last lent the store out to be changed.
    /// `None` outside a buffer, where there is no text to keep marks inside.
    pub(crate) text_len: Option<usize>,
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
        let id = match self.namespaces.get(&key) {
            Some(namespace) => namespace.id,
            None => self.allocate_namespace(),
        };
        let tree = self
            .namespaces
            .entry(key)
            .or_insert_with(|| Namespace {
                id,
                name: N::NAME,
                tree: Box::new(MarkTree::<N::Payload>::new(N::NAME, N::defaults())),
            })
            .tree
            .as_any_mut()
            .downcast_mut::<MarkTree<N::Payload>>()
            .expect("the entry is keyed by TypeId::of::<N>, so it holds N's tree");
        tree.text_len = self.text_len.unwrap_or(usize::MAX);
        tree
    }

    /// Drop a namespace and its marks. Re-registering `N` starts empty, and ids are never
    /// reused, so ids handed out before the drop stay dead.
    pub fn drop_namespace<N: MarkNamespace>(&mut self) -> bool {
        self.namespaces.remove(&TypeId::of::<N>()).is_some()
    }

    /// Resolve an id without naming its namespace. Yields *where*, never *what*: the payload
    /// cannot be typed without the namespace. Returns `None` for a hidden
    /// or removed mark, and for an id minted elsewhere.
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

    /// Attribution for listings and caps, counting the marks held, hidden ones included.
    pub fn namespaces(&self) -> impl Iterator<Item = (NamespaceId, &'static str, usize)> + '_ {
        self.namespaces.values().map(|ns| (ns.id, ns.name, ns.tree.held()))
    }

    /// Map every mark through `changes`, returning salvage for those the edits touch.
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
            list.field(namespace.name, &namespace.tree.held());
        }
        list.finish()
    }
}

#[cfg(test)]
mod tests;
