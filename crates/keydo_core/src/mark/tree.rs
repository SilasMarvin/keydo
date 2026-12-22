//! The B+tree backing one namespace's marks.

use ahash::AHashMap;
use ahash::AHashSet;
use keydo_stdx::range::Range;

use super::Mark;
use super::MarkFlags;
use super::MarkId;
use super::MarkOptions;
use super::SalvageEntry;
use super::map_ranges;
use crate::transaction::Change;
use crate::transaction::ChangeSet;

const CAPACITY: usize = 16;

/// Leaves and internal nodes live in separate arenas so that "a parent is always internal"
/// and "the id index names a leaf" are facts the compiler checks, not comments.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct LeafIdx(usize);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct InternalIdx(usize);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NodeRef {
    Leaf(LeafIdx),
    Internal(InternalIdx),
}

/// A position in some node's own coordinate space.
type Pos = i64;

fn absolute(local: Pos, acc: Pos) -> usize {
    let value = local + acc;
    assert!(value >= 0, "a mark resolved to a negative document position");
    value as usize
}

/// One mark, in the coordinate space of the leaf that holds it.
#[derive(Debug, Clone, Copy)]
struct Entry {
    id: MarkId,
    start: Pos,
    end: Pos,
    opts: MarkOptions,
    flags: MarkFlags,
    generation: u32,
}

/// One mark, in absolute document coordinates.
#[derive(Debug, Clone, Copy)]
struct Placed {
    id: MarkId,
    range: Range,
    opts: MarkOptions,
    flags: MarkFlags,
    generation: u32,
}

impl Entry {
    fn place(&self, acc: Pos) -> Placed {
        Placed {
            id: self.id,
            range: Range { start: absolute(self.start, acc), end: absolute(self.end, acc) },
            opts: self.opts,
            flags: self.flags,
            generation: self.generation,
        }
    }
}

impl Placed {
    fn local(&self, acc: Pos) -> Entry {
        Entry {
            id: self.id,
            start: self.range.start as Pos - acc,
            end: self.range.end as Pos - acc,
            opts: self.opts,
            flags: self.flags,
            generation: self.generation,
        }
    }

    fn mark(&self) -> Mark {
        Mark { id: self.id, range: self.range, flags: self.flags }
    }
}

#[derive(Debug, Clone, Copy)]
struct Child {
    node: NodeRef,
    /// Pending shift for this entire subtree.
    shift: Pos,
    /// Subtree bounds, already expressed in the *parent's* coordinate.
    min_start: Pos,
    max_end: Pos,
}

#[derive(Debug)]
struct Leaf {
    entries: Vec<Entry>,
    parent: Option<InternalIdx>,
}

#[derive(Debug)]
struct Internal {
    children: Vec<Child>,
    parent: Option<InternalIdx>,
}

/// Marks for one namespace, plus their payloads.
#[derive(Debug)]
pub struct MarkTree<P> {
    /// Options [`Self::insert`] applies, declared by the owning namespace.
    defaults: MarkOptions,
    leaves: Vec<Leaf>,
    internals: Vec<Internal>,
    free_leaves: Vec<LeafIdx>,
    free_internals: Vec<InternalIdx>,
    root: NodeRef,
    leaf_of: AHashMap<MarkId, LeafIdx>,
    payloads: AHashMap<MarkId, P>,
    len: usize,
}

impl<P> MarkTree<P> {
    pub(crate) fn new(defaults: MarkOptions) -> Self {
        Self {
            defaults,
            leaves: vec![Leaf { entries: Vec::new(), parent: None }],
            internals: Vec::new(),
            free_leaves: Vec::new(),
            free_internals: Vec::new(),
            root: NodeRef::Leaf(LeafIdx(0)),
            leaf_of: AHashMap::new(),
            payloads: AHashMap::new(),
            len: 0,
        }
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    // ----- Mutation -----

    pub fn insert(&mut self, range: Range, payload: P) -> MarkId {
        self.insert_with(range, self.defaults, payload)
    }

    pub fn insert_with(&mut self, range: Range, opts: MarkOptions, payload: P) -> MarkId {
        let id = MarkId::next();
        self.attach(Placed {
            id,
            range: Range { start: range.start, end: range.end.max(range.start) },
            opts,
            flags: MarkFlags::EMPTY,
            generation: 0,
        });
        self.payloads.insert(id, payload);
        self.len += 1;
        id
    }

    /// Insert many marks. Order is free; [`Self::replace_all`] is the path that builds
    /// nodes directly.
    pub fn extend(&mut self, marks: impl IntoIterator<Item = (Range, P)>) {
        let defaults = self.defaults;
        self.extend_with(marks.into_iter().map(|(range, payload)| (range, defaults, payload)));
    }

    pub fn extend_with(&mut self, marks: impl IntoIterator<Item = (Range, MarkOptions, P)>) {
        for (range, opts, payload) in marks {
            self.insert_with(range, opts, payload);
        }
    }

    /// Drop every mark and bulk-load a new set, in any order.
    pub fn replace_all(&mut self, marks: impl IntoIterator<Item = (Range, P)>) {
        let defaults = self.defaults;
        self.replace_all_with(marks.into_iter().map(|(range, payload)| (range, defaults, payload)));
    }

    pub fn replace_all_with(&mut self, marks: impl IntoIterator<Item = (Range, MarkOptions, P)>) {
        self.clear();
        let incoming: Vec<_> = marks.into_iter().collect();
        if incoming.is_empty() {
            return;
        }
        let ids = MarkId::reserve(incoming.len() as u64);
        let mut built = Vec::with_capacity(incoming.len());
        for (id, (range, opts, payload)) in ids.zip(incoming) {
            self.payloads.insert(id, payload);
            built.push(Entry {
                id,
                start: range.start as Pos,
                end: range.end.max(range.start) as Pos,
                opts,
                flags: MarkFlags::EMPTY,
                generation: 0,
            });
        }
        built.sort_unstable_by_key(|entry| (entry.start, entry.id));
        self.len = built.len();
        self.bulk_build(built);
    }

    pub fn remove(&mut self, id: MarkId) -> Option<P> {
        self.detach(id)?;
        self.len -= 1;
        self.payloads.remove(&id)
    }

    pub fn retain(&mut self, mut f: impl FnMut(Mark, &P) -> bool) {
        let doomed: Vec<MarkId> = self
            .collect_all()
            .into_iter()
            .filter(|placed| {
                let payload = self.payloads.get(&placed.id).expect("every mark has a payload");
                !f(placed.mark(), payload)
            })
            .map(|placed| placed.id)
            .collect();
        for id in doomed {
            self.remove(id);
        }
    }

    /// Explicit reposition. Bumps the mark's generation, which makes any pending salvage
    /// entry for it stale so undo will not clobber this placement.
    pub fn relocate(&mut self, id: MarkId, range: Range) -> bool {
        self.reposition(id, range, true, false)
    }

    /// Changes how mark `id` moves with later edits, leaving it where it is.
    pub fn set_options(&mut self, id: MarkId, opts: MarkOptions) -> bool {
        let Some(&leaf) = self.leaf_of.get(&id) else { return false };
        let entry = self.leaves[leaf.0].entries.iter_mut().find(|entry| entry.id == id);
        entry.map(|entry| entry.opts = opts).is_some()
    }

    pub fn clear(&mut self) {
        self.leaves.clear();
        self.leaves.push(Leaf { entries: Vec::new(), parent: None });
        self.internals.clear();
        self.free_leaves.clear();
        self.free_internals.clear();
        self.root = NodeRef::Leaf(LeafIdx(0));
        self.leaf_of.clear();
        self.payloads.clear();
        self.len = 0;
    }

    // ----- Queries -----

    pub fn get(&self, id: MarkId) -> Option<Mark> {
        Some(self.lookup(id)?.mark())
    }

    pub fn payload(&self, id: MarkId) -> Option<&P> {
        self.payloads.get(&id)
    }

    pub fn payload_mut(&mut self, id: MarkId) -> Option<&mut P> {
        self.payloads.get_mut(&id)
    }

    /// Marks intersecting `range`, half-open, ordered by start; marks sharing a start come
    /// in an unspecified order. A zero-width mark at `range.start` is included; one at
    /// `range.end` is not. An empty `range` yields nothing — use [`Self::at`] for a point.
    pub fn overlapping(&self, range: Range) -> impl Iterator<Item = Mark> + '_ {
        self.overlapping_placed(range).into_iter().map(|placed| placed.mark())
    }

    /// Fused variant, so a caller wanting both does not make a second call per mark.
    pub fn overlapping_with(&self, range: Range) -> impl Iterator<Item = (Mark, &P)> + '_ {
        self.overlapping(range).map(move |mark| {
            let payload = self.payloads.get(&mark.id).expect("every mark has a payload");
            (mark, payload)
        })
    }

    /// Marks whose range contains `pos`, plus point marks exactly at `pos`.
    ///
    /// An empty range cannot express this — a point at `pos` would be included as
    /// `range.start` and excluded as `range.end` — so it does not go through
    /// [`Self::overlapping`].
    pub fn at(&self, pos: usize) -> impl Iterator<Item = Mark> + '_ {
        self.collect_range(pos, pos)
            .into_iter()
            .filter(move |placed| {
                placed.range.start <= pos
                    && (pos < placed.range.end || placed.range.start == placed.range.end)
            })
            .map(|placed| placed.mark())
    }

    /// First mark starting strictly after `pos`.
    pub fn next_from(&self, pos: usize) -> Option<Mark> {
        self.step(self.root, 0, pos, true)
    }

    /// Last mark starting strictly before `pos`.
    pub fn prev_from(&self, pos: usize) -> Option<Mark> {
        self.step(self.root, 0, pos, false)
    }

    pub fn iter(&self) -> impl Iterator<Item = Mark> + '_ {
        self.collect_all().into_iter().map(|placed| placed.mark())
    }

    // ----- Splice -----

    /// Map every mark through `changes`, appending salvage for `undo_restore` marks whose
    /// mapping was lossy.
    ///
    /// Marks the edits touch are remapped individually through `changes`; everything else
    /// only moves, which is one addition per node on the path rather than one per mark.
    pub(crate) fn apply(&mut self, changes: &ChangeSet, salvage: &mut Vec<SalvageEntry>) {
        let edits: Vec<Change> = changes.changes_iter().collect();
        if edits.is_empty() {
            return;
        }

        let mut touched: Vec<Placed> = Vec::new();
        let mut seen = AHashSet::new();
        for (from, to, _) in &edits {
            for placed in self.collect_range(*from, *to) {
                if seen.insert(placed.id) {
                    touched.push(placed);
                }
            }
        }

        // Capture pre-edit positions before anything moves. A mark spanning two edits would
        // otherwise be recorded twice, the second time in intermediate coordinates.
        for placed in &touched {
            if placed.opts.undo_restore && lossy(placed, &edits) {
                salvage.push(SalvageEntry {
                    id: placed.id,
                    range: placed.range,
                    generation: placed.generation,
                });
            }
            self.detach(placed.id);
        }

        // Right to left, so each shift sees positions still in the coordinates its own edit
        // was recorded against.
        for (from, to, insert) in edits.iter().rev() {
            let inserted = insert.as_ref().map_or(0, |text| text.chars().count());
            let delta = inserted as Pos - (to - from) as Pos;
            if delta != 0 {
                self.shift_after(self.root, 0, *to, delta);
            }
        }

        touched.sort_unstable_by_key(|placed| placed.range.start);
        let mut mapped: Vec<Range> = touched.iter().map(|placed| placed.range).collect();
        map_ranges(changes, mapped.iter_mut().zip(&touched).map(|(range, p)| (range, p.opts)));
        for (placed, range) in touched.into_iter().zip(mapped) {
            let old = placed.range;
            // Collapsing to a point means every character between the endpoints is gone. A
            // mark that was already a point has no range to delete, so it only moves.
            let erased = old.end > old.start && range.start == range.end;
            if erased && placed.opts.invalidate && !placed.opts.undo_restore {
                self.payloads.remove(&placed.id);
                self.len -= 1;
                continue;
            }
            let mut flags = placed.flags;
            if erased && placed.opts.invalidate {
                flags.insert(MarkFlags::INVALID);
            }
            self.attach(Placed { range, flags, ..placed });
        }
    }

    /// Put salvaged marks back. Entries whose generation no longer matches are skipped: the
    /// owner repositioned the mark deliberately since the edit, and that wins. Entries from
    /// another namespace simply miss the lookup.
    pub(crate) fn restore(&mut self, salvage: &[SalvageEntry]) {
        for entry in salvage {
            let Some(current) = self.lookup(entry.id) else { continue };
            if current.generation != entry.generation {
                continue;
            }
            self.reposition(entry.id, entry.range, false, true);
        }
    }

    fn reposition(&mut self, id: MarkId, range: Range, bump: bool, revalidate: bool) -> bool {
        let Some(mut placed) = self.detach(id) else { return false };
        placed.range = Range { start: range.start, end: range.end.max(range.start) };
        if bump {
            placed.generation = placed.generation.wrapping_add(1);
        }
        if revalidate {
            placed.flags.remove(MarkFlags::INVALID);
        }
        self.attach(placed);
        true
    }

    // ----- Tree internals -----

    fn parent_of(&self, node: NodeRef) -> Option<InternalIdx> {
        match node {
            NodeRef::Leaf(leaf) => self.leaves[leaf.0].parent,
            NodeRef::Internal(internal) => self.internals[internal.0].parent,
        }
    }

    fn set_parent(&mut self, node: NodeRef, value: Option<InternalIdx>) {
        match node {
            NodeRef::Leaf(leaf) => self.leaves[leaf.0].parent = value,
            NodeRef::Internal(internal) => self.internals[internal.0].parent = value,
        }
    }

    fn child_index(&self, parent: InternalIdx, child: NodeRef) -> usize {
        self.internals[parent.0]
            .children
            .iter()
            .position(|c| c.node == child)
            .expect("a child is linked to its parent")
    }

    /// Bounds in the node's own coordinate. `None` when the subtree holds no marks.
    fn bounds(&self, node: NodeRef) -> Option<(Pos, Pos)> {
        match node {
            NodeRef::Leaf(leaf) => {
                let entries = &self.leaves[leaf.0].entries;
                let first = entries.first()?;
                let mut min = first.start;
                let mut max = first.end;
                for entry in entries {
                    min = min.min(entry.start);
                    max = max.max(entry.end);
                }
                Some((min, max))
            }
            NodeRef::Internal(internal) => {
                let children = &self.internals[internal.0].children;
                let first = children.first()?;
                let mut min = first.min_start;
                let mut max = first.max_end;
                for child in children {
                    min = min.min(child.min_start);
                    max = max.max(child.max_end);
                }
                Some((min, max))
            }
        }
    }

    /// Accumulated shift from the root down to `node`, so stored + acc is absolute.
    fn acc_of(&self, node: NodeRef) -> Pos {
        let mut acc = 0;
        let mut cur = node;
        while let Some(parent) = self.parent_of(cur) {
            let idx = self.child_index(parent, cur);
            acc += self.internals[parent.0].children[idx].shift;
            cur = NodeRef::Internal(parent);
        }
        acc
    }

    fn descend(&self, pos: usize) -> (LeafIdx, Pos) {
        let mut node = self.root;
        let mut acc = 0;
        loop {
            let internal = match node {
                NodeRef::Leaf(leaf) => return (leaf, acc),
                NodeRef::Internal(internal) => internal,
            };
            let children = &self.internals[internal.0].children;
            let mut idx = 0;
            for (i, child) in children.iter().enumerate() {
                if child.min_start + acc <= pos as Pos {
                    idx = i;
                } else {
                    break;
                }
            }
            acc += children[idx].shift;
            node = children[idx].node;
        }
    }

    fn attach(&mut self, placed: Placed) {
        let (leaf, acc) = self.descend(placed.range.start);
        let local = placed.local(acc);
        let entries = &mut self.leaves[leaf.0].entries;
        let at = entries
            .binary_search_by(|probe| (probe.start, probe.id).cmp(&(local.start, local.id)))
            .unwrap_or_else(|slot| slot);
        entries.insert(at, local);
        self.leaf_of.insert(placed.id, leaf);
        self.refresh_from(NodeRef::Leaf(leaf));
        self.split_leaf_if_needed(leaf);
    }

    /// Remove a mark from the tree, keeping its payload.
    fn detach(&mut self, id: MarkId) -> Option<Placed> {
        let leaf = self.leaf_of.remove(&id)?;
        let acc = self.acc_of(NodeRef::Leaf(leaf));
        let entries = &mut self.leaves[leaf.0].entries;
        let at = entries
            .iter()
            .position(|entry| entry.id == id)
            .expect("the id index names the leaf holding the mark");
        let local = entries.remove(at);
        let emptied = entries.is_empty();
        if emptied && self.leaves[leaf.0].parent.is_some() {
            self.detach_node(NodeRef::Leaf(leaf));
        } else {
            self.refresh_from(NodeRef::Leaf(leaf));
        }
        Some(local.place(acc))
    }

    fn lookup(&self, id: MarkId) -> Option<Placed> {
        let leaf = *self.leaf_of.get(&id)?;
        let acc = self.acc_of(NodeRef::Leaf(leaf));
        let entry = self.leaves[leaf.0].entries.iter().find(|entry| entry.id == id)?;
        Some(entry.place(acc))
    }

    fn refresh_from(&mut self, node: NodeRef) {
        let mut cur = node;
        while let Some(parent) = self.parent_of(cur) {
            let Some((min, max)) = self.bounds(cur) else { break };
            let idx = self.child_index(parent, cur);
            let child = &mut self.internals[parent.0].children[idx];
            child.min_start = min + child.shift;
            child.max_end = max + child.shift;
            cur = NodeRef::Internal(parent);
        }
    }

    fn detach_node(&mut self, node: NodeRef) {
        let Some(parent) = self.parent_of(node) else { return };
        let idx = self.child_index(parent, node);
        self.internals[parent.0].children.remove(idx);
        let remaining = self.internals[parent.0].children.len();
        self.release(node);

        if remaining == 0 {
            match self.internals[parent.0].parent {
                Some(_) => self.detach_node(NodeRef::Internal(parent)),
                None => {
                    // The whole tree emptied; start over from a single empty leaf.
                    self.free_internals.push(parent);
                    self.root = NodeRef::Leaf(self.alloc_leaf(Vec::new(), None));
                }
            }
            return;
        }
        if remaining == 1 && self.root == NodeRef::Internal(parent) {
            // Collapse a root that no longer branches, so repeated deletion cannot leave a
            // tall spine of single-child nodes.
            let only = self.internals[parent.0].children[0];
            if only.shift != 0 {
                self.push_shift(only.node, only.shift);
            }
            self.root = only.node;
            self.set_parent(only.node, None);
            self.free_internals.push(parent);
            return;
        }
        self.refresh_from(NodeRef::Internal(parent));
    }

    /// Fold a pending shift into a node's own stored coordinates.
    fn push_shift(&mut self, node: NodeRef, delta: Pos) {
        match node {
            NodeRef::Leaf(leaf) => {
                for entry in &mut self.leaves[leaf.0].entries {
                    entry.start += delta;
                    entry.end += delta;
                }
            }
            NodeRef::Internal(internal) => {
                for child in &mut self.internals[internal.0].children {
                    child.shift += delta;
                    child.min_start += delta;
                    child.max_end += delta;
                }
            }
        }
    }

    fn alloc_leaf(&mut self, entries: Vec<Entry>, parent: Option<InternalIdx>) -> LeafIdx {
        let leaf = Leaf { entries, parent };
        match self.free_leaves.pop() {
            Some(idx) => {
                self.leaves[idx.0] = leaf;
                idx
            }
            None => {
                self.leaves.push(leaf);
                LeafIdx(self.leaves.len() - 1)
            }
        }
    }

    fn alloc_internal(&mut self, children: Vec<Child>, parent: Option<InternalIdx>) -> InternalIdx {
        let internal = Internal { children, parent };
        match self.free_internals.pop() {
            Some(idx) => {
                self.internals[idx.0] = internal;
                idx
            }
            None => {
                self.internals.push(internal);
                InternalIdx(self.internals.len() - 1)
            }
        }
    }

    fn release(&mut self, node: NodeRef) {
        match node {
            NodeRef::Leaf(leaf) => self.free_leaves.push(leaf),
            NodeRef::Internal(internal) => self.free_internals.push(internal),
        }
    }

    fn split_leaf_if_needed(&mut self, leaf: LeafIdx) {
        if self.leaves[leaf.0].entries.len() <= CAPACITY {
            return;
        }
        let parent = self.leaves[leaf.0].parent;
        let entries = &mut self.leaves[leaf.0].entries;
        let upper = entries.split_off(entries.len() / 2);
        let sibling = self.alloc_leaf(upper, parent);

        let moved: Vec<MarkId> =
            self.leaves[sibling.0].entries.iter().map(|entry| entry.id).collect();
        for id in moved {
            self.leaf_of.insert(id, sibling);
        }

        self.link_sibling(NodeRef::Leaf(leaf), NodeRef::Leaf(sibling), parent);
    }

    fn split_internal_if_needed(&mut self, internal: InternalIdx) {
        if self.internals[internal.0].children.len() <= CAPACITY {
            return;
        }
        let parent = self.internals[internal.0].parent;
        let children = &mut self.internals[internal.0].children;
        let upper = children.split_off(children.len() / 2);
        let sibling = self.alloc_internal(upper, parent);

        let moved: Vec<NodeRef> =
            self.internals[sibling.0].children.iter().map(|child| child.node).collect();
        for child in moved {
            self.set_parent(child, Some(sibling));
        }

        self.link_sibling(NodeRef::Internal(internal), NodeRef::Internal(sibling), parent);
    }

    /// Put a freshly split half beside its original, growing a new root if there was none.
    fn link_sibling(&mut self, node: NodeRef, sibling: NodeRef, parent: Option<InternalIdx>) {
        let (node_min, node_max) = self.bounds(node).expect("a split half is never empty");
        let (sib_min, sib_max) = self.bounds(sibling).expect("a split half is never empty");

        match parent {
            Some(parent) => {
                let idx = self.child_index(parent, node);
                let children = &mut self.internals[parent.0].children;
                // Both halves keep the coordinate space the original child had, so they
                // share its shift.
                let shift = children[idx].shift;
                children[idx].min_start = node_min + shift;
                children[idx].max_end = node_max + shift;
                children.insert(
                    idx + 1,
                    Child {
                        node: sibling,
                        shift,
                        min_start: sib_min + shift,
                        max_end: sib_max + shift,
                    },
                );
                self.refresh_from(NodeRef::Internal(parent));
                self.split_internal_if_needed(parent);
            }
            None => {
                let root = self.alloc_internal(
                    vec![
                        Child { node, shift: 0, min_start: node_min, max_end: node_max },
                        Child { node: sibling, shift: 0, min_start: sib_min, max_end: sib_max },
                    ],
                    None,
                );
                self.set_parent(node, Some(root));
                self.set_parent(sibling, Some(root));
                self.root = NodeRef::Internal(root);
            }
        }
    }

    /// Shift every mark whose start is strictly after `pos`.
    ///
    /// Marks straddling `pos` must already be detached; this moves whole marks only.
    fn shift_after(&mut self, node: NodeRef, acc: Pos, pos: usize, delta: Pos) {
        let internal = match node {
            NodeRef::Leaf(leaf) => {
                for entry in &mut self.leaves[leaf.0].entries {
                    if entry.start + acc > pos as Pos {
                        entry.start += delta;
                        entry.end += delta;
                    }
                }
                return;
            }
            NodeRef::Internal(internal) => internal,
        };

        // Children partition marks by start, so only the last child starting at or before
        // `pos` can hold marks on both sides of it; everything after shifts wholesale.
        let mut straddling = None;
        for (i, child) in self.internals[internal.0].children.iter().enumerate() {
            if child.min_start + acc <= pos as Pos {
                straddling = Some(i);
            } else {
                break;
            }
        }

        let first_whole = straddling.map_or(0, |i| i + 1);
        for child in self.internals[internal.0].children.iter_mut().skip(first_whole) {
            child.shift += delta;
            child.min_start += delta;
            child.max_end += delta;
        }

        if let Some(idx) = straddling {
            let child = self.internals[internal.0].children[idx];
            self.shift_after(child.node, acc + child.shift, pos, delta);
            if let Some((min, max)) = self.bounds(child.node) {
                let slot = &mut self.internals[internal.0].children[idx];
                slot.min_start = min + child.shift;
                slot.max_end = max + child.shift;
            }
        }
    }

    /// Marks intersecting the closed interval `[lo, hi]`, in absolute coordinates.
    fn collect_range(&self, lo: usize, hi: usize) -> Vec<Placed> {
        let mut out = Vec::new();
        self.collect_into(self.root, 0, lo as Pos, hi as Pos, &mut out);
        out
    }

    fn collect_into(&self, node: NodeRef, acc: Pos, lo: Pos, hi: Pos, out: &mut Vec<Placed>) {
        match node {
            NodeRef::Leaf(leaf) => {
                for entry in &self.leaves[leaf.0].entries {
                    if entry.end + acc >= lo && entry.start + acc <= hi {
                        out.push(entry.place(acc));
                    }
                }
            }
            NodeRef::Internal(internal) => {
                for child in &self.internals[internal.0].children {
                    if child.min_start + acc > hi {
                        break;
                    }
                    if child.max_end + acc < lo {
                        continue;
                    }
                    self.collect_into(child.node, acc + child.shift, lo, hi, out);
                }
            }
        }
    }

    fn overlapping_placed(&self, range: Range) -> Vec<Placed> {
        if range.end < range.start {
            return Vec::new();
        }
        self.collect_range(range.start, range.end)
            .into_iter()
            .filter(|placed| {
                if placed.range.start == placed.range.end {
                    placed.range.start >= range.start && placed.range.start < range.end
                } else {
                    placed.range.start < range.end && placed.range.end > range.start
                }
            })
            .collect()
    }

    fn collect_all(&self) -> Vec<Placed> {
        let mut out = Vec::with_capacity(self.len);
        self.collect_all_into(self.root, 0, &mut out);
        out
    }

    fn collect_all_into(&self, node: NodeRef, acc: Pos, out: &mut Vec<Placed>) {
        match node {
            NodeRef::Leaf(leaf) => {
                out.extend(self.leaves[leaf.0].entries.iter().map(|entry| entry.place(acc)));
            }
            NodeRef::Internal(internal) => {
                for child in &self.internals[internal.0].children {
                    self.collect_all_into(child.node, acc + child.shift, out);
                }
            }
        }
    }

    fn step(&self, node: NodeRef, acc: Pos, pos: usize, forward: bool) -> Option<Mark> {
        match node {
            NodeRef::Leaf(leaf) => {
                let mut matching = self.leaves[leaf.0]
                    .entries
                    .iter()
                    .filter(|entry| {
                        let start = entry.start + acc;
                        if forward { start > pos as Pos } else { start < pos as Pos }
                    })
                    .map(|entry| entry.place(acc));
                if forward { matching.next() } else { matching.next_back() }
                    .map(|placed| placed.mark())
            }
            NodeRef::Internal(internal) => {
                let children = &self.internals[internal.0].children;
                // Children before the one covering `pos` hold only smaller starts, and those
                // after it only larger, so the search starts there and fans out one way.
                let mut covering = 0;
                for (i, child) in children.iter().enumerate() {
                    if child.min_start + acc <= pos as Pos {
                        covering = i;
                    } else {
                        break;
                    }
                }
                let order: Vec<usize> = if forward {
                    (covering..children.len()).collect()
                } else {
                    (0..=covering).rev().collect()
                };
                for i in order {
                    let child = children[i];
                    if let Some(found) = self.step(child.node, acc + child.shift, pos, forward) {
                        return Some(found);
                    }
                }
                None
            }
        }
    }

    fn bulk_build(&mut self, entries: Vec<Entry>) {
        self.leaves.clear();
        self.internals.clear();
        self.free_leaves.clear();
        self.free_internals.clear();
        self.leaf_of.clear();

        let per_leaf = CAPACITY * 3 / 4;
        let mut level: Vec<NodeRef> = Vec::new();
        for chunk in entries.chunks(per_leaf) {
            let leaf = self.alloc_leaf(chunk.to_vec(), None);
            for entry in chunk {
                self.leaf_of.insert(entry.id, leaf);
            }
            level.push(NodeRef::Leaf(leaf));
        }
        if level.is_empty() {
            self.root = NodeRef::Leaf(self.alloc_leaf(Vec::new(), None));
            return;
        }

        while level.len() > 1 {
            let mut parents = Vec::new();
            for chunk in level.chunks(CAPACITY) {
                let children: Vec<Child> = chunk
                    .iter()
                    .map(|&node| {
                        let (min, max) = self.bounds(node).expect("a built node is never empty");
                        Child { node, shift: 0, min_start: min, max_end: max }
                    })
                    .collect();
                let parent = self.alloc_internal(children, None);
                for &node in chunk {
                    self.set_parent(node, Some(parent));
                }
                parents.push(NodeRef::Internal(parent));
            }
            level = parents;
        }
        self.root = level[0];
        self.set_parent(self.root, None);
    }

    #[cfg(test)]
    fn check_invariants(&self) {
        let mut seen = 0;
        self.check_node(self.root, &mut seen);
        assert_eq!(seen, self.len, "tree holds a different number of marks than `len`");
        assert_eq!(self.leaf_of.len(), self.len, "id index disagrees with the tree");
        assert_eq!(self.payloads.len(), self.len, "payload table disagrees with the tree");
        assert!(self.parent_of(self.root).is_none(), "the root has a parent");

        let mut free_leaves: Vec<usize> = self.free_leaves.iter().map(|idx| idx.0).collect();
        free_leaves.sort_unstable();
        let distinct = free_leaves.len();
        free_leaves.dedup();
        assert_eq!(free_leaves.len(), distinct, "the leaf free list holds a duplicate index");

        let mut free_internals: Vec<usize> = self.free_internals.iter().map(|idx| idx.0).collect();
        free_internals.sort_unstable();
        let distinct = free_internals.len();
        free_internals.dedup();
        assert_eq!(
            free_internals.len(),
            distinct,
            "the internal free list holds a duplicate index"
        );

        for placed in self.collect_all() {
            assert!(placed.range.start <= placed.range.end, "mark {:?} is inverted", placed.id);
            let leaf = self.leaf_of.get(&placed.id).expect("every mark is in the id index");
            assert!(
                self.leaves[leaf.0].entries.iter().any(|entry| entry.id == placed.id),
                "the id index points at the wrong leaf for {:?}",
                placed.id
            );
        }
    }

    /// Greatest mark start in the subtree, in the node's own coordinate.
    #[cfg(test)]
    fn max_start(&self, node: NodeRef) -> Option<Pos> {
        match node {
            NodeRef::Leaf(leaf) => {
                self.leaves[leaf.0].entries.iter().map(|entry| entry.start).max()
            }
            NodeRef::Internal(internal) => self.internals[internal.0]
                .children
                .iter()
                .filter_map(|child| Some(self.max_start(child.node)? + child.shift))
                .max(),
        }
    }

    #[cfg(test)]
    fn check_node(&self, node: NodeRef, seen: &mut usize) {
        match node {
            NodeRef::Leaf(leaf) => {
                let entries = &self.leaves[leaf.0].entries;
                *seen += entries.len();
                assert!(entries.len() <= CAPACITY, "a leaf is over capacity");
                for pair in entries.windows(2) {
                    assert!(
                        (pair[0].start, pair[0].id) <= (pair[1].start, pair[1].id),
                        "leaf entries are out of order"
                    );
                }
            }
            NodeRef::Internal(internal) => {
                let children = &self.internals[internal.0].children;
                assert!(!children.is_empty(), "an internal node was left with no children");
                for child in children {
                    assert_eq!(
                        self.parent_of(child.node),
                        Some(internal),
                        "a child does not point back at its parent"
                    );
                    let (min, max) = self.bounds(child.node).expect("a linked node is never empty");
                    assert_eq!(child.min_start, min + child.shift, "cached min_start is stale");
                    assert_eq!(child.max_end, max + child.shift, "cached max_end is stale");
                    self.check_node(child.node, seen);
                }
                assert!(children.len() <= CAPACITY, "an internal node is over capacity");
                for pair in children.windows(2) {
                    assert!(
                        pair[0].min_start <= pair[1].min_start,
                        "children are out of order by min_start"
                    );
                    // The shift walk assumes only the last child starting at or before a
                    // point can hold marks on both sides of it, which needs the children to
                    // partition starts, not merely to be ordered by their minimum.
                    if let Some(max) = self.max_start(pair[0].node) {
                        assert!(
                            max + pair[0].shift <= pair[1].min_start,
                            "children overlap by start"
                        );
                    }
                }
            }
        }
    }
}

/// Whether the edits destroy information about where a mark was, so mapping it forward
/// cannot be undone by mapping it back.
fn lossy(placed: &Placed, edits: &[Change]) -> bool {
    // Edits are sorted and disjoint, so none before the first that ends at or after the start.
    let first = edits.partition_point(|(_, to, _)| *to < placed.range.start);
    edits[first..]
        .iter()
        .take_while(|(from, _, _)| *from <= placed.range.end)
        .any(|(from, to, _)| to > from)
}

#[cfg(test)]
mod tests {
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

            let mut tree = MarkTree::<u32>::new(MarkOptions::default());
            let mut planted = Vec::new();
            for i in 0..rng.random_range(1..40) {
                let start = rng.random_range(0..=len);
                let range = Range { start, end: rng.random_range(start..=len) };
                let opts = MarkOptions {
                    start_assoc: ASSOCS[rng.random_range(0..ASSOCS.len())],
                    end_assoc: ASSOCS[rng.random_range(0..ASSOCS.len())],
                    invalidate: false,
                    undo_restore: true,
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
            let mut tree = MarkTree::<u32>::new(MarkOptions::default());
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
        let mut tree = MarkTree::<u32>::new(MarkOptions::default());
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

            let mut tree = MarkTree::<u32>::new(MarkOptions::default());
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
                    invalidate: false,
                    undo_restore: true,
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
            let mut tree = MarkTree::<u32>::new(MarkOptions::default());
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
        let mut tree = MarkTree::<u32>::new(MarkOptions::default());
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
        let mut tree = MarkTree::<u32>::new(MarkOptions::default());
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

    #[test]
    fn collapse_matrix() {
        let document = Rope::from("0123456789");
        let erasure = erase(&document, 2, 8);

        for (invalidate, undo_restore) in
            [(false, false), (false, true), (true, false), (true, true)]
        {
            let mut tree = MarkTree::<u32>::new(MarkOptions::default());
            let opts = MarkOptions { invalidate, undo_restore, ..MarkOptions::default() };
            let id = tree.insert_with(Range { start: 3, end: 6 }, opts, 0);

            tree.apply(erasure.changes(), &mut Vec::new());
            tree.check_invariants();

            let label = format!("invalidate={invalidate} undo_restore={undo_restore}");
            match (invalidate, undo_restore) {
                (true, false) => assert!(tree.get(id).is_none(), "{label}"),
                _ => {
                    let mark = tree.get(id).expect(&label);
                    assert!(mark.is_point(), "{label}");
                    assert_eq!(mark.flags.contains(MarkFlags::INVALID), invalidate, "{label}");
                }
            }
        }
    }

    #[test]
    fn a_point_mark_never_invalidates() {
        let document = Rope::from("0123456789");
        let mut tree = MarkTree::<u32>::new(MarkOptions::default());
        let opts = MarkOptions { invalidate: true, ..MarkOptions::default() };
        let id = tree.insert_with(Range { start: 5, end: 5 }, opts, 0);

        tree.apply(erase(&document, 2, 8).changes(), &mut Vec::new());

        let mark = tree.get(id).expect("a point has no range to delete, so it only moves");
        assert!(mark.is_valid());
        assert_eq!(mark.range, Range { start: 2, end: 2 });
    }

    #[test]
    fn overlapping_is_half_open() {
        let mut tree = MarkTree::<u32>::new(MarkOptions::default());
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
        let mut tree = MarkTree::<u32>::new(MarkOptions::default());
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
        let mut tree = MarkTree::<u32>::new(MarkOptions::default());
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
        let mut tree = MarkTree::<u32>::new(MarkOptions::default());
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

        let mut incremental = MarkTree::<u32>::new(MarkOptions::default());
        for (i, range) in ranges.iter().enumerate() {
            incremental.insert(*range, i as u32);
        }
        incremental.check_invariants();

        let mut bulk = MarkTree::<u32>::new(MarkOptions::default());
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
        let mut tree = MarkTree::<u32>::new(MarkOptions::default());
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
}
