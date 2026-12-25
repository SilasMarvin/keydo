//! A window's jump list, kept in the window's extensions.

use std::collections::VecDeque;
use std::fmt;
use std::num::ParseIntError;
use std::str::FromStr;

use keydo_core::buffer::store::BufferReads;
use keydo_core::mark::MarkId;
use keydo_core::movement::Direction;
use keydo_core::selection::Range;
use keydo_core::selection::Selection;
use keydo_types::BufferId;
use serde::Deserialize;
use serde::Serialize;
use smallvec::SmallVec;

use crate::Jumps;
use crate::Location;

/// Most jumps a window keeps before it forgets the oldest.
pub const CAPACITY: usize = 30;

/// Names a jump uniquely within its window's list, even after the jump leaves it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct JumpId(u64);

impl fmt::Display for JumpId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl FromStr for JumpId {
    type Err = ParseIntError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        s.parse().map(Self)
    }
}

/// A place a window jumped away from: a selection, held as marks so it follows edits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Jump {
    id: JumpId,
    buffer: BufferId,
    ranges: Vec<(MarkId, Direction)>,
    primary: usize,
}

impl Jump {
    pub(crate) fn new(buffer: BufferId, ranges: Vec<(MarkId, Direction)>, primary: usize) -> Self {
        Self { id: JumpId::default(), buffer, ranges, primary }
    }

    pub fn id(&self) -> JumpId {
        self.id
    }

    pub fn buffer(&self) -> BufferId {
        self.buffer
    }

    pub(crate) fn marks(&self) -> impl Iterator<Item = MarkId> + '_ {
        self.ranges.iter().map(|(id, _)| *id)
    }

    /// Where the jump is now, or `None` once its buffer has closed.
    pub fn resolve(&self, buffers: &BufferReads) -> Option<Location> {
        let buffer = buffers.get(self.buffer)?;
        let guard = buffer.read();
        let tree = guard.marks().get::<Jumps>()?;
        let ranges = self
            .ranges
            .iter()
            .map(|(id, direction)| {
                let mark = tree.get(*id)?;
                Some(Range::new(mark.range.start, mark.range.end).with_direction(*direction))
            })
            .collect::<Option<SmallVec<[Range; 1]>>>()?;
        Some(Location { buffer: self.buffer, selection: Selection::new(ranges, self.primary) })
    }
}

/// A window's jumps, oldest first, and which of them the window is at.
#[derive(Debug, Default)]
pub struct JumpList {
    jumps: VecDeque<Jump>,
    /// `jumps.len()` while the window is past the newest jump.
    current: usize,
    next_id: u64,
}

impl JumpList {
    pub fn jumps(&self) -> impl Iterator<Item = &Jump> + '_ {
        self.jumps.iter()
    }

    /// The index of the jump the window is at; [`Self::len`] when it is past the newest.
    pub fn current(&self) -> usize {
        self.current
    }

    pub fn len(&self) -> usize {
        self.jumps.len()
    }

    pub fn is_empty(&self) -> bool {
        self.jumps.is_empty()
    }

    pub fn get(&self, index: usize) -> Option<&Jump> {
        self.jumps.get(index)
    }

    /// The index of the jump `id` names, or `None` once it has left the list.
    pub fn position(&self, id: JumpId) -> Option<usize> {
        self.jumps.iter().position(|jump| jump.id == id)
    }

    pub(crate) fn newest(&self) -> Option<&Jump> {
        self.jumps.back()
    }

    pub(crate) fn at_head(&self) -> bool {
        self.current == self.jumps.len()
    }

    pub(crate) fn set_current(&mut self, index: usize) {
        self.current = index.min(self.jumps.len());
    }

    /// Forgets every jump ahead of the current one, handing them back.
    pub(crate) fn truncate_forward(&mut self) -> Vec<Jump> {
        let dropped = self.jumps.drain(self.current.min(self.jumps.len())..).collect();
        self.current = self.jumps.len();
        dropped
    }

    /// Appends `jump` under a fresh id and moves past it, handing back the oldest jumps it pushed
    /// out.
    pub(crate) fn push(&mut self, mut jump: Jump) -> Vec<Jump> {
        jump.id = JumpId(self.next_id);
        self.next_id += 1;
        self.jumps.push_back(jump);
        let over = self.jumps.len().saturating_sub(CAPACITY);
        let evicted = self.jumps.drain(..over).collect();
        self.current = self.jumps.len();
        evicted
    }

    /// Keeps the jumps `keep` accepts, holding the window at the same jump where it survives.
    pub(crate) fn retain(&mut self, mut keep: impl FnMut(&Jump) -> bool) -> Vec<Jump> {
        let mut dropped = Vec::new();
        let mut kept = VecDeque::with_capacity(self.jumps.len());
        let mut current = self.current;
        for (index, jump) in self.jumps.drain(..).enumerate() {
            if keep(&jump) {
                kept.push_back(jump);
            } else {
                if index < self.current {
                    current -= 1;
                }
                dropped.push(jump);
            }
        }
        self.jumps = kept;
        self.current = current.min(self.jumps.len());
        dropped
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIRST: BufferId = BufferId::new(1);
    const SECOND: BufferId = BufferId::new(2);
    const THIRD: BufferId = BufferId::new(3);
    const FOURTH: BufferId = BufferId::new(4);

    fn jump(buffer: BufferId) -> Jump {
        Jump::new(buffer, Vec::new(), 0)
    }

    fn buffers(list: &JumpList) -> Vec<BufferId> {
        list.jumps().map(Jump::buffer).collect()
    }

    #[test]
    fn a_push_moves_past_the_newest_jump() {
        let mut list = JumpList::default();
        list.push(jump(FIRST));
        list.push(jump(SECOND));

        assert_eq!(buffers(&list), [FIRST, SECOND]);
        assert!(list.at_head());
    }

    #[test]
    fn every_pushed_jump_gets_its_own_id() {
        let mut list = JumpList::default();
        list.push(jump(FIRST));
        list.push(jump(FIRST));
        let ids: Vec<JumpId> = list.jumps().map(Jump::id).collect();

        assert_ne!(ids[0], ids[1]);
        assert_eq!(list.position(ids[1]), Some(1));
        assert_eq!(ids[1].to_string().parse(), Ok(ids[1]));
    }

    #[test]
    fn the_oldest_jump_goes_once_the_list_is_full() {
        let mut list = JumpList::default();
        let oldest = BufferId::new(0);
        for buffer in 0..CAPACITY as u64 {
            assert!(list.push(jump(BufferId::new(buffer))).is_empty());
        }
        let newest = BufferId::new(CAPACITY as u64);

        let evicted = list.push(jump(newest));

        assert_eq!(evicted.iter().map(Jump::buffer).collect::<Vec<_>>(), [oldest]);
        assert_eq!(list.len(), CAPACITY);
        assert_eq!(list.newest().map(Jump::buffer), Some(newest));
    }

    #[test]
    fn truncating_forgets_what_lies_ahead() {
        let mut list = JumpList::default();
        for buffer in [FIRST, SECOND, THIRD, FOURTH] {
            list.push(jump(buffer));
        }
        list.set_current(1);

        let dropped = list.truncate_forward();

        assert_eq!(dropped.iter().map(Jump::buffer).collect::<Vec<_>>(), [SECOND, THIRD, FOURTH]);
        assert_eq!(buffers(&list), [FIRST]);
        assert!(list.at_head());
    }

    #[test]
    fn retaining_keeps_the_window_at_the_same_jump() {
        let mut list = JumpList::default();
        for buffer in [FIRST, SECOND, FIRST, THIRD] {
            list.push(jump(buffer));
        }
        list.set_current(3);

        let dropped = list.retain(|jump| jump.buffer() != FIRST);

        assert_eq!(dropped.len(), 2);
        assert_eq!(buffers(&list), [SECOND, THIRD]);
        assert_eq!(list.get(list.current()).map(Jump::buffer), Some(THIRD));
    }
}
