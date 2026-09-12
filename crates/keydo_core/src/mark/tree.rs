//! The B+tree backing one namespace's marks.

use ahash::AHashMap;
use ahash::AHashSet;
use keydo_stdx::range::Range;

use super::Mark;
use super::MarkFlags;
use super::MarkId;
use super::MarkOptions;
use super::SalvageEntry;
use super::map_range;
use crate::transaction::Change;
use crate::transaction::ChangeSet;

const CAPACITY: usize = 16;

type NodeIdx = usize;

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
    node: NodeIdx,
    /// Pending shift for this entire subtree.
    shift: Pos,
    /// Subtree bounds, already expressed in the *parent's* coordinate.
    min_start: Pos,
    max_end: Pos,
}

#[derive(Debug)]
enum Node {
    Leaf { entries: Vec<Entry>, parent: Option<NodeIdx> },
    Internal { children: Vec<Child>, parent: Option<NodeIdx> },
}

/// Marks for one namespace, plus their payloads.
#[derive(Debug)]
pub struct MarkTree<P> {
    /// Options [`Self::insert`] applies, declared by the owning namespace.
    defaults: MarkOptions,
    nodes: Vec<Node>,
    free: Vec<NodeIdx>,
    root: NodeIdx,
    leaf_of: AHashMap<MarkId, NodeIdx>,
    payloads: AHashMap<MarkId, P>,
    len: usize,
}

impl<P> MarkTree<P> {
    pub(crate) fn new(defaults: MarkOptions) -> Self {
        Self {
            defaults,
            nodes: vec![Node::Leaf { entries: Vec::new(), parent: None }],
            free: Vec::new(),
            root: 0,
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

    /// Drop every mark and bulk-load a new set. `marks` must be sorted by start.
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
        let mut last_start = 0;
        for (id, (range, opts, payload)) in ids.zip(incoming) {
            debug_assert!(range.start >= last_start, "bulk load requires marks sorted by start");
            last_start = range.start;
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

    pub fn clear(&mut self) {
        self.nodes.clear();
        self.nodes.push(Node::Leaf { entries: Vec::new(), parent: None });
        self.free.clear();
        self.root = 0;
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

        for placed in touched {
            let old = placed.range;
            let range = map_range(changes, old, placed.opts);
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

    fn parent_of(&self, node: NodeIdx) -> Option<NodeIdx> {
        match &self.nodes[node] {
            Node::Leaf { parent, .. } | Node::Internal { parent, .. } => *parent,
        }
    }

    fn set_parent(&mut self, node: NodeIdx, value: Option<NodeIdx>) {
        match &mut self.nodes[node] {
            Node::Leaf { parent, .. } | Node::Internal { parent, .. } => *parent = value,
        }
    }

    fn child_index(&self, parent: NodeIdx, child: NodeIdx) -> usize {
        let Node::Internal { children, .. } = &self.nodes[parent] else {
            unreachable!("a parent is always internal")
        };
        children.iter().position(|c| c.node == child).expect("child is linked to its parent")
    }

    /// Bounds in the node's own coordinate. `None` when the subtree holds no marks.
    fn bounds(&self, node: NodeIdx) -> Option<(Pos, Pos)> {
        match &self.nodes[node] {
            Node::Leaf { entries, .. } => {
                let first = entries.first()?;
                let mut min = first.start;
                let mut max = first.end;
                for entry in entries {
                    min = min.min(entry.start);
                    max = max.max(entry.end);
                }
                Some((min, max))
            }
            Node::Internal { children, .. } => {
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
    fn acc_of(&self, node: NodeIdx) -> Pos {
        let mut acc = 0;
        let mut cur = node;
        while let Some(parent) = self.parent_of(cur) {
            let idx = self.child_index(parent, cur);
            let Node::Internal { children, .. } = &self.nodes[parent] else { unreachable!() };
            acc += children[idx].shift;
            cur = parent;
        }
        acc
    }

    fn descend(&self, pos: usize) -> (NodeIdx, Pos) {
        let mut node = self.root;
        let mut acc = 0;
        loop {
            let Node::Internal { children, .. } = &self.nodes[node] else { return (node, acc) };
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
        let Node::Leaf { entries, .. } = &mut self.nodes[leaf] else { unreachable!() };
        let at = entries
            .binary_search_by(|probe| (probe.start, probe.id).cmp(&(local.start, local.id)))
            .unwrap_or_else(|slot| slot);
        entries.insert(at, local);
        self.leaf_of.insert(placed.id, leaf);
        self.refresh_from(leaf);
        self.split_if_needed(leaf);
    }

    /// Remove a mark from the tree, keeping its payload.
    fn detach(&mut self, id: MarkId) -> Option<Placed> {
        let leaf = self.leaf_of.remove(&id)?;
        let acc = self.acc_of(leaf);
        let Node::Leaf { entries, .. } = &mut self.nodes[leaf] else { unreachable!() };
        let at = entries
            .iter()
            .position(|entry| entry.id == id)
            .expect("the id index names the leaf holding the mark");
        let local = entries.remove(at);
        let emptied = entries.is_empty();
        if emptied && self.parent_of(leaf).is_some() {
            self.detach_node(leaf);
        } else {
            self.refresh_from(leaf);
        }
        Some(local.place(acc))
    }

    fn lookup(&self, id: MarkId) -> Option<Placed> {
        let leaf = *self.leaf_of.get(&id)?;
        let acc = self.acc_of(leaf);
        let Node::Leaf { entries, .. } = &self.nodes[leaf] else { unreachable!() };
        let entry = entries.iter().find(|entry| entry.id == id)?;
        Some(entry.place(acc))
    }

    fn refresh_from(&mut self, node: NodeIdx) {
        let mut cur = node;
        while let Some(parent) = self.parent_of(cur) {
            let Some((min, max)) = self.bounds(cur) else { break };
            let idx = self.child_index(parent, cur);
            let Node::Internal { children, .. } = &mut self.nodes[parent] else { unreachable!() };
            let shift = children[idx].shift;
            children[idx].min_start = min + shift;
            children[idx].max_end = max + shift;
            cur = parent;
        }
    }

    fn detach_node(&mut self, node: NodeIdx) {
        let Some(parent) = self.parent_of(node) else { return };
        let idx = self.child_index(parent, node);
        let Node::Internal { children, .. } = &mut self.nodes[parent] else { unreachable!() };
        children.remove(idx);
        let remaining = children.len();
        self.free.push(node);

        if remaining == 0 {
            match self.parent_of(parent) {
                Some(_) => self.detach_node(parent),
                None => {
                    // The whole tree emptied; start over from a single empty leaf.
                    self.free.push(parent);
                    let leaf = self.alloc(Node::Leaf { entries: Vec::new(), parent: None });
                    self.root = leaf;
                }
            }
            return;
        }
        if remaining == 1 && parent == self.root {
            // Collapse a root that no longer branches, so repeated deletion cannot leave a
            // tall spine of single-child nodes.
            let Node::Internal { children, .. } = &self.nodes[parent] else { unreachable!() };
            let only = children[0];
            if only.shift != 0 {
                self.push_shift(only.node, only.shift);
            }
            self.root = only.node;
            self.set_parent(only.node, None);
            self.free.push(parent);
            return;
        }
        self.refresh_from(parent);
    }

    /// Fold a pending shift into a node's own stored coordinates.
    fn push_shift(&mut self, node: NodeIdx, delta: Pos) {
        match &mut self.nodes[node] {
            Node::Leaf { entries, .. } => {
                for entry in entries {
                    entry.start += delta;
                    entry.end += delta;
                }
            }
            Node::Internal { children, .. } => {
                for child in children {
                    child.shift += delta;
                    child.min_start += delta;
                    child.max_end += delta;
                }
            }
        }
    }

    fn alloc(&mut self, node: Node) -> NodeIdx {
        match self.free.pop() {
            Some(idx) => {
                self.nodes[idx] = node;
                idx
            }
            None => {
                self.nodes.push(node);
                self.nodes.len() - 1
            }
        }
    }

    fn split_if_needed(&mut self, node: NodeIdx) {
        let over = match &self.nodes[node] {
            Node::Leaf { entries, .. } => entries.len() > CAPACITY,
            Node::Internal { children, .. } => children.len() > CAPACITY,
        };
        if !over {
            return;
        }

        let parent = self.parent_of(node);
        let sibling = match &mut self.nodes[node] {
            Node::Leaf { entries, .. } => {
                let upper = entries.split_off(entries.len() / 2);
                Node::Leaf { entries: upper, parent }
            }
            Node::Internal { children, .. } => {
                let upper = children.split_off(children.len() / 2);
                Node::Internal { children: upper, parent }
            }
        };
        let sibling = self.alloc(sibling);

        match &self.nodes[sibling] {
            Node::Leaf { entries, .. } => {
                let ids: Vec<MarkId> = entries.iter().map(|entry| entry.id).collect();
                for id in ids {
                    self.leaf_of.insert(id, sibling);
                }
            }
            Node::Internal { children, .. } => {
                let moved: Vec<NodeIdx> = children.iter().map(|child| child.node).collect();
                for child in moved {
                    self.set_parent(child, Some(sibling));
                }
            }
        }

        let (node_min, node_max) = self.bounds(node).expect("a split half is never empty");
        let (sib_min, sib_max) = self.bounds(sibling).expect("a split half is never empty");

        match parent {
            Some(parent) => {
                let idx = self.child_index(parent, node);
                let Node::Internal { children, .. } = &mut self.nodes[parent] else {
                    unreachable!()
                };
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
                self.refresh_from(parent);
                self.split_if_needed(parent);
            }
            None => {
                let root = self.alloc(Node::Internal {
                    children: vec![
                        Child { node, shift: 0, min_start: node_min, max_end: node_max },
                        Child { node: sibling, shift: 0, min_start: sib_min, max_end: sib_max },
                    ],
                    parent: None,
                });
                self.set_parent(node, Some(root));
                self.set_parent(sibling, Some(root));
                self.root = root;
            }
        }
    }

    /// Shift every mark whose start is strictly after `pos`.
    ///
    /// Marks straddling `pos` must already be detached; this moves whole marks only.
    fn shift_after(&mut self, node: NodeIdx, acc: Pos, pos: usize, delta: Pos) {
        let children = match &self.nodes[node] {
            Node::Leaf { .. } => {
                let Node::Leaf { entries, .. } = &mut self.nodes[node] else { unreachable!() };
                for entry in entries.iter_mut() {
                    if entry.start + acc > pos as Pos {
                        entry.start += delta;
                        entry.end += delta;
                    }
                }
                return;
            }
            Node::Internal { children, .. } => children.clone(),
        };

        // Children partition marks by start, so only the last child starting at or before
        // `pos` can hold marks on both sides of it; everything after shifts wholesale.
        let mut straddling = None;
        for (i, child) in children.iter().enumerate() {
            if child.min_start + acc <= pos as Pos {
                straddling = Some(i);
            } else {
                break;
            }
        }

        let first_whole = straddling.map_or(0, |i| i + 1);
        let Node::Internal { children, .. } = &mut self.nodes[node] else { unreachable!() };
        for child in children.iter_mut().skip(first_whole) {
            child.shift += delta;
            child.min_start += delta;
            child.max_end += delta;
        }

        if let Some(idx) = straddling {
            let child = children[idx];
            self.shift_after(child.node, acc + child.shift, pos, delta);
            if let Some((min, max)) = self.bounds(child.node) {
                let Node::Internal { children, .. } = &mut self.nodes[node] else { unreachable!() };
                children[idx].min_start = min + child.shift;
                children[idx].max_end = max + child.shift;
            }
        }
    }

    /// Marks intersecting the closed interval `[lo, hi]`, in absolute coordinates.
    fn collect_range(&self, lo: usize, hi: usize) -> Vec<Placed> {
        let mut out = Vec::new();
        self.collect_into(self.root, 0, lo as Pos, hi as Pos, &mut out);
        out
    }

    fn collect_into(&self, node: NodeIdx, acc: Pos, lo: Pos, hi: Pos, out: &mut Vec<Placed>) {
        match &self.nodes[node] {
            Node::Leaf { entries, .. } => {
                for entry in entries {
                    if entry.end + acc >= lo && entry.start + acc <= hi {
                        out.push(entry.place(acc));
                    }
                }
            }
            Node::Internal { children, .. } => {
                for child in children {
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

    fn collect_all_into(&self, node: NodeIdx, acc: Pos, out: &mut Vec<Placed>) {
        match &self.nodes[node] {
            Node::Leaf { entries, .. } => {
                out.extend(entries.iter().map(|entry| entry.place(acc)));
            }
            Node::Internal { children, .. } => {
                for child in children {
                    self.collect_all_into(child.node, acc + child.shift, out);
                }
            }
        }
    }

    fn step(&self, node: NodeIdx, acc: Pos, pos: usize, forward: bool) -> Option<Mark> {
        match &self.nodes[node] {
            Node::Leaf { entries, .. } => {
                let mut matching = entries
                    .iter()
                    .filter(|entry| {
                        let start = entry.start + acc;
                        if forward { start > pos as Pos } else { start < pos as Pos }
                    })
                    .map(|entry| entry.place(acc));
                if forward { matching.next() } else { matching.next_back() }
                    .map(|placed| placed.mark())
            }
            Node::Internal { children, .. } => {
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
        self.nodes.clear();
        self.free.clear();
        self.leaf_of.clear();

        let per_leaf = CAPACITY * 3 / 4;
        let mut level: Vec<NodeIdx> = Vec::new();
        for chunk in entries.chunks(per_leaf) {
            let leaf = self.alloc(Node::Leaf { entries: chunk.to_vec(), parent: None });
            for entry in chunk {
                self.leaf_of.insert(entry.id, leaf);
            }
            level.push(leaf);
        }
        if level.is_empty() {
            self.nodes.push(Node::Leaf { entries: Vec::new(), parent: None });
            self.root = 0;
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
                let parent = self.alloc(Node::Internal { children, parent: None });
                for &node in chunk {
                    self.set_parent(node, Some(parent));
                }
                parents.push(parent);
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

        let mut free = self.free.clone();
        free.sort_unstable();
        let distinct = free.len();
        free.dedup();
        assert_eq!(free.len(), distinct, "the free list holds a duplicate index");

        for placed in self.collect_all() {
            assert!(placed.range.start <= placed.range.end, "mark {:?} is inverted", placed.id);
            let leaf = self.leaf_of.get(&placed.id).expect("every mark is in the id index");
            let Node::Leaf { entries, .. } = &self.nodes[*leaf] else {
                panic!("the id index points at an internal node")
            };
            assert!(
                entries.iter().any(|entry| entry.id == placed.id),
                "the id index points at the wrong leaf for {:?}",
                placed.id
            );
        }
    }

    /// Greatest mark start in the subtree, in the node's own coordinate.
    #[cfg(test)]
    fn max_start(&self, node: NodeIdx) -> Option<Pos> {
        match &self.nodes[node] {
            Node::Leaf { entries, .. } => entries.iter().map(|entry| entry.start).max(),
            Node::Internal { children, .. } => children
                .iter()
                .filter_map(|child| Some(self.max_start(child.node)? + child.shift))
                .max(),
        }
    }

    #[cfg(test)]
    fn check_node(&self, node: NodeIdx, seen: &mut usize) {
        match &self.nodes[node] {
            Node::Leaf { entries, .. } => {
                *seen += entries.len();
                assert!(entries.len() <= CAPACITY, "a leaf is over capacity");
                for pair in entries.windows(2) {
                    assert!(
                        (pair[0].start, pair[0].id) <= (pair[1].start, pair[1].id),
                        "leaf entries are out of order"
                    );
                }
            }
            Node::Internal { children, .. } => {
                assert!(!children.is_empty(), "an internal node was left with no children");
                for child in children {
                    assert_eq!(
                        self.parent_of(child.node),
                        Some(node),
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
    edits
        .iter()
        .any(|(from, to, _)| to > from && placed.range.start <= *to && placed.range.end >= *from)
}

#[cfg(test)]
mod tests {
    use rand::Rng;
    use rand::SeedableRng;
    use rand::rngs::StdRng;
    use ropey::Rope;

    use super::*;
    use crate::Tendril;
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
