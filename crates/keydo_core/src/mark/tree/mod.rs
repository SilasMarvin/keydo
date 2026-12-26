//! The B+tree backing one namespace's marks.

use ahash::AHashMap;
use ahash::AHashSet;
use keydo_stdx::range::Range;

use super::Mark;
use super::MarkId;
use super::MarkOptions;
use super::SalvageEntry;
use super::WhenErased;
use super::erased;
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
    hidden: bool,
    generation: u32,
}

/// One mark, in absolute document coordinates.
#[derive(Debug, Clone, Copy)]
struct Placed {
    id: MarkId,
    range: Range,
    opts: MarkOptions,
    hidden: bool,
    generation: u32,
}

impl Entry {
    fn place(&self, acc: Pos) -> Placed {
        Placed {
            id: self.id,
            range: Range { start: absolute(self.start, acc), end: absolute(self.end, acc) },
            opts: self.opts,
            hidden: self.hidden,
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
            hidden: self.hidden,
            generation: self.generation,
        }
    }

    fn mark(&self) -> Mark {
        Mark { id: self.id, range: self.range }
    }

    fn salvage(&self) -> SalvageEntry {
        SalvageEntry {
            id: self.id,
            range: self.range,
            opts: self.opts,
            hidden: self.hidden,
            generation: self.generation,
        }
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
///
/// In a buffer, a range given to any method that places a mark is cut short at the end of the text,
/// and one wholly past it becomes a point there.
#[derive(Debug)]
pub struct MarkTree<P> {
    /// Options [`Self::insert`] applies, declared by the owning namespace.
    defaults: MarkOptions,
    /// The owning namespace's name, for the log.
    name: &'static str,
    /// The length, in chars, of the text a mark must lie within. The buffer sets it each time it
    /// lends the tree out to be changed; a tree outside any buffer has no limit.
    pub(super) text_len: usize,
    /// Whether a mark past the end of the text has been logged.
    warned: bool,
    leaves: Vec<Leaf>,
    internals: Vec<Internal>,
    free_leaves: Vec<LeafIdx>,
    free_internals: Vec<InternalIdx>,
    root: NodeRef,
    leaf_of: AHashMap<MarkId, LeafIdx>,
    payloads: AHashMap<MarkId, P>,
    len: usize,
    /// How many of those are hidden.
    hidden: usize,
}

impl<P> MarkTree<P> {
    pub(crate) fn new(name: &'static str, defaults: MarkOptions) -> Self {
        Self {
            defaults,
            name,
            text_len: usize::MAX,
            warned: false,
            leaves: vec![Leaf { entries: Vec::new(), parent: None }],
            internals: Vec::new(),
            free_leaves: Vec::new(),
            free_internals: Vec::new(),
            root: NodeRef::Leaf(LeafIdx(0)),
            leaf_of: AHashMap::new(),
            payloads: AHashMap::new(),
            len: 0,
            hidden: 0,
        }
    }

    /// How many marks the queries can yield.
    pub fn len(&self) -> usize {
        self.len - self.hidden
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// How many marks the tree holds, hidden ones included.
    pub(crate) fn held(&self) -> usize {
        self.len
    }

    // ----- Mutation -----

    /// `range`, cut short at the end of the text. Logs only the first, as a bulk load may hold
    /// many.
    fn inside(&mut self, range: Range) -> Range {
        let Self { text_len, name, .. } = *self;
        if range.end.max(range.start) > text_len && !self.warned {
            self.warned = true;
            tracing::warn!(
                "{name} put a mark at {range:?}, past the end of the text at {text_len}. It was cut \
                 short, and later ones will not be logged."
            );
        }
        let start = range.start.min(text_len);
        Range { start, end: range.end.clamp(start, text_len) }
    }

    pub fn insert(&mut self, range: Range, payload: P) -> MarkId {
        self.insert_with(range, self.defaults, payload)
    }

    pub fn insert_with(&mut self, range: Range, opts: MarkOptions, payload: P) -> MarkId {
        let id = MarkId::next();
        let range = self.inside(range);
        self.attach(Placed { id, range, opts, hidden: false, generation: 0 });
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
            let range = self.inside(range);
            built.push(Entry {
                id,
                start: range.start as Pos,
                end: range.end as Pos,
                opts,
                hidden: false,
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

    /// Keeps the marks `f` accepts, asking about hidden ones too.
    pub fn retain(&mut self, mut f: impl FnMut(MarkId, &P) -> bool) {
        let doomed: Vec<MarkId> = self
            .collect_all()
            .into_iter()
            .filter(|placed| {
                let payload = self.payloads.get(&placed.id).expect("every mark has a payload");
                !f(placed.id, payload)
            })
            .map(|placed| placed.id)
            .collect();
        for id in doomed {
            self.remove(id);
        }
    }

    /// Explicit reposition, which shows a hidden mark. Bumps the mark's generation, which makes any
    /// pending salvage entry for it stale so undo will not clobber this placement.
    pub fn relocate(&mut self, id: MarkId, range: Range) -> bool {
        let Some(mut placed) = self.detach(id) else { return false };
        placed.range = self.inside(range);
        placed.hidden = false;
        placed.generation = placed.generation.wrapping_add(1);
        self.attach(placed);
        true
    }

    /// Changes how mark `id` moves with later edits, leaving it where it is. One hidden is shown
    /// when it is no longer to hide.
    pub fn set_options(&mut self, id: MarkId, opts: MarkOptions) -> bool {
        let Some(&leaf) = self.leaf_of.get(&id) else { return false };
        let entry = self.leaves[leaf.0].entries.iter_mut().find(|entry| entry.id == id);
        let entry = entry.expect("the id index names the leaf holding the mark");
        entry.opts = opts;
        if entry.hidden && opts.when_erased != WhenErased::Hide {
            entry.hidden = false;
            self.hidden -= 1;
        }
        true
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
        self.hidden = 0;
    }

    // ----- Queries -----
    //
    // None of these yields a hidden mark.

    /// Where mark `id` is, or `None` when it is hidden or was removed. [`Self::is_hidden`] tells
    /// the two apart.
    pub fn get(&self, id: MarkId) -> Option<Mark> {
        self.lookup(id).filter(|placed| !placed.hidden).map(|placed| placed.mark())
    }

    /// Whether mark `id` is hidden, as [`WhenErased::Hide`] says, rather than shown or removed.
    pub fn is_hidden(&self, id: MarkId) -> bool {
        self.lookup(id).is_some_and(|placed| placed.hidden)
    }

    /// Mark `id`'s payload, which a hidden mark keeps.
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
        self.overlapping_placed(range)
            .into_iter()
            .filter(|placed| !placed.hidden)
            .map(|placed| placed.mark())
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
                !placed.hidden
                    && placed.range.start <= pos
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
        self.collect_all().into_iter().filter(|placed| !placed.hidden).map(|placed| placed.mark())
    }

    // ----- Splice -----

    /// Map every mark through `changes`, appending salvage for those the edits touch.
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

        // Capture marks before anything moves. One spanning two edits would otherwise be recorded
        // twice, the second time in intermediate coordinates.
        for placed in &touched {
            if placed.opts.when_erased != WhenErased::Remove {
                salvage.push(placed.salvage());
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

        let mut mapped: Vec<Range> = touched.iter().map(|placed| placed.range).collect();
        map_ranges(changes, mapped.iter_mut().zip(&touched).map(|(range, p)| (range, p.opts)));
        for (mut placed, range) in touched.into_iter().zip(mapped) {
            if erased(placed.range, &edits) {
                match placed.opts.when_erased {
                    WhenErased::Keep => {}
                    WhenErased::Hide => placed.hidden = true,
                    WhenErased::Remove => {
                        self.payloads.remove(&placed.id);
                        self.len -= 1;
                        continue;
                    }
                }
            }
            self.attach(Placed { range, ..placed });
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
            self.detach(entry.id);
            self.attach(Placed {
                range: entry.range,
                // Its options may have changed since.
                hidden: entry.hidden && current.opts.when_erased == WhenErased::Hide,
                ..current
            });
        }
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
        self.hidden += usize::from(placed.hidden);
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
        self.hidden -= usize::from(local.hidden);
        let emptied = self.leaves[leaf.0].entries.is_empty();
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
                        !entry.hidden
                            && if forward { start > pos as Pos } else { start < pos as Pos }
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
        let hidden = self.collect_all().iter().filter(|placed| placed.hidden).count();
        assert_eq!(hidden, self.hidden, "tree hides a different number of marks than it says");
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

#[cfg(test)]
mod tests;
