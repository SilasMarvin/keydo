//! Marks: positions and ranges in a buffer that survive edits.

pub mod store;
pub mod tree;

use std::any::Any;
use std::num::NonZeroU64;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering;

use keydo_stdx::range::Range;

use crate::transaction::Assoc;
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct MarkFlags(u8);

impl MarkFlags {
    pub const EMPTY: Self = Self(0);
    /// The mark's range was deleted in full and it was created with
    /// [`MarkOptions::invalidate`]. Hidden from queries unless explicitly included.
    pub const INVALID: Self = Self(1 << 0);

    pub fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }

    pub(crate) fn insert(&mut self, other: Self) {
        self.0 |= other.0;
    }

    pub(crate) fn remove(&mut self, other: Self) {
        self.0 &= !other.0;
    }
}

/// What every positional query yields: owned, so no borrow escapes into tree storage.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct Mark {
    pub id: MarkId,
    pub range: Range,
    pub flags: MarkFlags,
}

impl Mark {
    pub fn is_point(&self) -> bool {
        self.range.start == self.range.end
    }

    pub fn is_valid(&self) -> bool {
        !self.flags.contains(MarkFlags::INVALID)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct MarkOptions {
    /// Gravity of `range.start`.
    pub start_assoc: Assoc,
    /// Gravity of `range.end`, which meets `start` when the two would cross.
    pub end_assoc: Assoc,
    /// Hide, rather than collapse, the mark when its entire range is deleted. With
    /// `undo_restore` off the mark is removed instead, since nothing could ever un-hide it.
    pub invalidate: bool,
    /// Restore the exact pre-edit range when surrounding text is deleted and then restored
    /// by undo.
    pub undo_restore: bool,
}

impl MarkOptions {
    /// A mark that keeps out of text typed at either end and comes back on undo.
    pub const fn new() -> Self {
        Self {
            start_assoc: Assoc::After,
            end_assoc: Assoc::Before,
            invalidate: false,
            undo_restore: true,
        }
    }

    pub const fn with_start_assoc(mut self, start_assoc: Assoc) -> Self {
        self.start_assoc = start_assoc;
        self
    }

    pub const fn with_end_assoc(mut self, end_assoc: Assoc) -> Self {
        self.end_assoc = end_assoc;
        self
    }

    pub const fn with_invalidate(mut self, invalidate: bool) -> Self {
        self.invalidate = invalidate;
        self
    }

    pub const fn with_undo_restore(mut self, undo_restore: bool) -> Self {
        self.undo_restore = undo_restore;
        self
    }
}

impl Default for MarkOptions {
    fn default() -> Self {
        Self::new()
    }
}

/// Pre-edit position of a mark whose mapping through an edit was lossy, captured so undo and
/// redo can put it back exactly.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct SalvageEntry {
    pub id: MarkId,
    pub range: Range,
    /// The mark's generation when captured. Restore skips an entry whose generation no longer
    /// matches, so an explicit `relocate` between the edit and the undo is not clobbered.
    pub generation: u32,
}

/// Salvage for one revision. Two-sided because undo is itself an edit: the inversion's
/// deletions destroy positions exactly as the forward transaction's do.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct RevisionSalvage {
    /// Captured applying the forward transaction; replayed on undo.
    pub undo: Vec<SalvageEntry>,
    /// Captured applying the inversion; replayed on redo.
    pub redo: Vec<SalvageEntry>,
}

impl RevisionSalvage {
    pub fn is_empty(&self) -> bool {
        self.undo.is_empty() && self.redo.is_empty()
    }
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
mod tests {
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

        assert_eq!(
            map_range(&changes, Range { start: 5, end: 5 }, opts),
            Range { start: 8, end: 8 }
        );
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

        assert_eq!(
            map_range(&changes, Range { start: 5, end: 5 }, opts),
            Range { start: 5, end: 8 }
        );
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
}
