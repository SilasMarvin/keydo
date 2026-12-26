//! Marks: positions and ranges in a buffer that survive edits.

pub mod store;
pub mod tree;

use std::any::Any;
use std::num::NonZeroU64;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering;

use ahash::AHashSet;
use keydo_stdx::range::Range;

use crate::transaction::Assoc;
use crate::transaction::Change;
use crate::transaction::ChangeSet;

/// A plugin's mark namespace. Typed so two plugins cannot collide; named so marks are
/// attributable in listings and cap diagnostics.
pub trait MarkNamespace: Any + Send + Sync {
    const NAME: &'static str;

    type Payload: Send + Sync + 'static;

    fn defaults() -> MarkOptions {
        MarkOptions::default()
    }
}

/// Identifies a namespace within one [`MarkStore`](store::MarkStore), for attribution and caps.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct NamespaceId(u16);

impl NamespaceId {
    pub fn get(self) -> u16 {
        self.0
    }

    pub(crate) fn new(value: u16) -> Self {
        Self(value)
    }
}

static NEXT_MARK: AtomicU64 = AtomicU64::new(1);

/// Opaque and never reused. Counted process-wide, so ids minted for different buffers never
/// collide.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct MarkId(NonZeroU64);

impl MarkId {
    pub(crate) fn next() -> Self {
        Self::at(NEXT_MARK.fetch_add(1, Ordering::Relaxed))
    }

    /// Reserve `count` consecutive ids, so a bulk load pays one atomic rather than one per
    /// mark.
    pub(crate) fn reserve(count: u64) -> impl Iterator<Item = Self> {
        let first = NEXT_MARK.fetch_add(count, Ordering::Relaxed);
        (first..first + count).map(Self::at)
    }

    fn at(value: u64) -> Self {
        Self(NonZeroU64::new(value).expect("the mark counter starts at 1 and only grows"))
    }
}

/// What every query yields: owned, so no borrow escapes into tree storage.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct Mark {
    pub id: MarkId,
    pub range: Range,
}

impl Mark {
    pub fn is_point(&self) -> bool {
        self.range.start == self.range.end
    }
}

/// What becomes of a mark once an edit leaves none of the text it covered, whether that was deleted
/// or replaced.
///
/// A mark is never erased while it is a point, as it covers no text. One that should go with its
/// line has to cover the line, line ending included.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum WhenErased {
    /// It stays, as a point or over the replacement, whichever its gravities give.
    #[default]
    Keep,
    /// No query yields it until undo or redo brings its text back, or its owner places it again.
    /// For marks that cannot be worked out again, such as what a user made. Its owner removes it
    /// once done with it, as the text may never come back.
    Hide,
    /// It is removed for good. For marks that are worked out again after an edit: undo does not
    /// bring one back, nor put one that is left exactly where it was.
    Remove,
}

/// How a mark moves with edits. Undo and redo put it back exactly where it was, unless it is
/// [`WhenErased::Remove`].
///
/// By default text typed at either end stays out of the mark. One that is emptied and filled again,
/// as a field is, needs [`Assoc::Before`] at its start and [`Assoc::After`] at its end to take that
/// in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct MarkOptions {
    /// Gravity of `range.start`.
    pub start_assoc: Assoc,
    /// Gravity of `range.end`, which meets `start` when the two would cross.
    pub end_assoc: Assoc,
    /// What becomes of the mark once none of its text is left.
    pub when_erased: WhenErased,
}

impl MarkOptions {
    /// A mark that keeps out of text typed at either end, and stays when its text is gone.
    pub const fn new() -> Self {
        Self { start_assoc: Assoc::After, end_assoc: Assoc::Before, when_erased: WhenErased::Keep }
    }

    pub const fn with_start_assoc(mut self, start_assoc: Assoc) -> Self {
        self.start_assoc = start_assoc;
        self
    }

    pub const fn with_end_assoc(mut self, end_assoc: Assoc) -> Self {
        self.end_assoc = end_assoc;
        self
    }

    pub const fn with_when_erased(mut self, when_erased: WhenErased) -> Self {
        self.when_erased = when_erased;
        self
    }
}

impl Default for MarkOptions {
    fn default() -> Self {
        Self::new()
    }
}

/// A mark as it was before an edit that touched it, so undo and redo can put it back exactly.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SalvageEntry {
    pub id: MarkId,
    pub range: Range,
    pub opts: MarkOptions,
    pub hidden: bool,
    /// The mark's generation when captured. Restore skips an entry whose generation no longer
    /// matches, so an explicit `relocate` between the edit and the undo is not clobbered.
    pub generation: u32,
}

/// Salvage for one revision. Two-sided because undo is itself an edit: the inversion's
/// deletions destroy positions exactly as the forward transaction's do.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct RevisionSalvage {
    /// Captured applying the forward transaction; replayed on undo.
    pub undo: Vec<SalvageEntry>,
    /// Captured applying the inversion; replayed on redo.
    pub redo: Vec<SalvageEntry>,
}

impl RevisionSalvage {
    /// Takes in what a later edit, folded into this revision, captured. `inversion` takes the text
    /// that edit was made to back to the text before the revision.
    pub fn fold(&mut self, mut later: Vec<SalvageEntry>, inversion: &ChangeSet) {
        // Captured against the old inversion's text; the new one maps marks back instead.
        self.redo.clear();
        if later.is_empty() {
            return;
        }
        // What the revision already holds for a mark is from before its first edit.
        let held: AHashSet<_> =
            self.undo.iter().map(|entry| (entry.id, entry.generation)).collect();
        later.retain(|entry| !held.contains(&(entry.id, entry.generation)));
        let edits: Vec<Change> = inversion.changes_iter().collect();
        for entry in &mut later {
            // It was on text typed in this revision, which undo takes away.
            entry.hidden |=
                entry.opts.when_erased == WhenErased::Hide && erased(entry.range, &edits);
        }
        map_ranges(inversion, later.iter_mut().map(|entry| (&mut entry.range, entry.opts)));
        self.undo.append(&mut later);
    }
}

/// Whether `edits` leave none of the text `range` covers. A point covers none to begin with.
pub(crate) fn erased(range: Range, edits: &[Change]) -> bool {
    // Edits are sorted with text between them, so only the first to reach the end can cover it.
    let first = edits.partition_point(|(_, to, _)| *to < range.end);
    range.end > range.start && edits.get(first).is_some_and(|(from, _, _)| *from <= range.start)
}

/// Map a mark's range through `changes`; endpoints that would cross meet at `start`.
#[cfg(test)]
pub(crate) fn map_range(changes: &ChangeSet, mut range: Range, opts: MarkOptions) -> Range {
    map_ranges(changes, [(&mut range, opts)]);
    range
}

/// Map marks' ranges through `changes` in one pass over it.
pub(crate) fn map_ranges<'a>(
    changes: &ChangeSet,
    ranges: impl IntoIterator<Item = (&'a mut Range, MarkOptions)>,
) {
    let mut ranges: Vec<_> = ranges.into_iter().collect();
    let mut endpoints: Vec<_> = ranges
        .iter_mut()
        .flat_map(|(range, opts)| {
            let Range { start, end } = &mut **range;
            [(start, opts.start_assoc), (end, opts.end_assoc)]
        })
        .collect();
    // A mark spanning others puts its end before their starts; unsorted, each start rewinds.
    endpoints.sort_unstable_by_key(|(pos, _)| **pos);
    changes.update_positions(endpoints.into_iter());
    for (range, _) in ranges {
        range.end = range.end.max(range.start);
    }
}

#[cfg(test)]
mod tests;
