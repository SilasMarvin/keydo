//! The abbreviations being typed in one buffer, followed through its edits.

use std::ops::Range;

use keydo_core::Tendril;
use keydo_core::mode::ModeId;
use keydo_core::selection::Selection;
use keydo_core::transaction::ChangeSet;
use keydo_core::transaction::Transaction;
use keydo_core::window::WindowId;
use ropey::Rope;

use crate::table::CURSOR;
use crate::table::Table;

/// Where an abbreviation was typed: its window, and the mode it was typed in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Origin {
    pub(crate) window: WindowId,
    pub(crate) mode: ModeId,
}

/// One abbreviation being typed: the leader, then what follows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Tracked {
    /// The leader's char offset.
    leader: usize,
    leader_char: char,
    text: String,
    /// Typed on past every key it could begin, so it goes in at once.
    finished: bool,
    pub(crate) origin: Origin,
}

impl Tracked {
    /// The leader through the end of what follows it.
    pub(crate) fn range(&self) -> Range<usize> {
        self.leader..self.end()
    }

    fn start(&self) -> usize {
        self.leader + 1
    }

    fn end(&self) -> usize {
        self.start() + self.text.chars().count()
    }

    /// Whether a cursor at `pos` is on it: just before its leader through just after its end.
    pub(crate) fn holds(&self, pos: usize) -> bool {
        self.range().contains(&pos) || pos == self.end()
    }

    /// Follows the edit of `from..to` into `inserted`.
    fn follow(&mut self, from: usize, to: usize, inserted: &str, table: &Table) -> Followed {
        let (start, end) = (self.start(), self.end());
        let inserted_len = inserted.chars().count();
        if start <= from && to <= end {
            self.finished = false;
            if from == end && !table.any_starts_with(&format!("{}{inserted}", self.text)) {
                self.finished = true;
                return Followed::Unaffected;
            }
            let head: String = self.text.chars().take(from - start).collect();
            let tail: String = self.text.chars().skip(to - start).collect();
            self.text = format!("{head}{inserted}{tail}");
            Followed::Affected
        } else if to <= self.leader {
            self.leader = self.leader + inserted_len - (to - from);
            Followed::Unaffected
        } else if from >= end {
            Followed::Unaffected
        } else {
            Followed::Lost
        }
    }
}

enum Followed {
    /// The edit changed what follows the leader.
    Affected,
    Unaffected,
    /// The edit crossed its bounds, so it is no longer followed.
    Lost,
}

/// A tracked abbreviation's text going in for its symbol.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Replacement {
    range: Range<usize>,
    /// What the range held when the abbreviation was last followed.
    typed: String,
    text: String,
    /// Where in `text`, in chars, a cursor at the abbreviation's end goes.
    cursor: Option<usize>,
}

/// The abbreviations being typed in one buffer, kept in its extensions; never overlapping.
#[derive(Debug, Default)]
pub(crate) struct Pending {
    /// The buffer's mutation epoch the ranges are measured against.
    pub(crate) version: u64,
    tracked: Vec<Tracked>,
}

impl Pending {
    pub(crate) fn is_empty(&self) -> bool {
        self.tracked.is_empty()
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = &Tracked> {
        self.tracked.iter()
    }

    /// Follows the edit that made `version`; a `leader` it types starts an abbreviation. After a
    /// version it did not follow, what it tracked is measured against text that is gone, so it is
    /// dropped.
    pub(crate) fn follow(
        &mut self,
        changes: &ChangeSet,
        version: u64,
        typed: Option<(Origin, char)>,
        table: &Table,
    ) {
        if !self.tracked.is_empty() && version != self.version + 1 {
            tracing::debug!(
                from = self.version,
                to = version,
                "missed an edit; dropping abbreviations"
            );
            self.tracked.clear();
        }
        self.version = version;
        let mut edits: Vec<_> = changes.changes_iter().collect();
        // From the bottom up, so each edit is measured before those above it move it.
        edits.reverse();
        for (from, to, inserted) in edits {
            let inserted = inserted.as_deref().unwrap_or("");
            let mut affected = false;
            self.tracked.retain_mut(|tracked| match tracked.follow(from, to, inserted, table) {
                Followed::Affected => {
                    affected = true;
                    true
                }
                Followed::Unaffected => true,
                Followed::Lost => false,
            });
            let Some((origin, leader)) = typed else { continue };
            let mut chars = inserted.chars();
            if !affected && chars.next() == Some(leader) && chars.next().is_none() {
                let tracked = Tracked {
                    leader: from,
                    leader_char: leader,
                    text: String::new(),
                    finished: false,
                    origin,
                };
                self.tracked.push(tracked);
            }
        }
    }

    /// Those typed on past every key, and with `eager`, those naming one key and no longer one.
    pub(crate) fn take_due(&mut self, table: &Table, eager: bool) -> Vec<Tracked> {
        self.take(|tracked| {
            tracked.finished || (eager && table.is_unique_and_complete(&tracked.text))
        })
    }

    pub(crate) fn take(&mut self, mut taken: impl FnMut(&Tracked) -> bool) -> Vec<Tracked> {
        let (out, kept) = self.tracked.drain(..).partition(|tracked| taken(tracked));
        self.tracked = kept;
        out
    }
}

/// What each of `tracked` goes in as; one with nothing to stand for stays as typed.
pub(crate) fn replacements(tracked: &[Tracked], table: &Table) -> Vec<Replacement> {
    let mut replacements: Vec<Replacement> = tracked
        .iter()
        .filter_map(|tracked| {
            let symbol = table.replacement(&tracked.text)?;
            let cursor = symbol.find(CURSOR).map(|at| symbol[..at].chars().count());
            let text = symbol.replacen(CURSOR, "", 1);
            let typed = format!("{}{}", tracked.leader_char, tracked.text);
            Some(Replacement { range: tracked.range(), typed, text, cursor })
        })
        .collect();
    replacements.sort_by_key(|replacement| replacement.range.start);
    replacements
}

/// `replacements` as one edit of `rope`, with `selection` moved through it: a cursor at the end of
/// an abbreviation lands after its symbol, or where the symbol puts it. One whose range no longer
/// holds what was typed there is left out.
pub(crate) fn transaction(
    rope: &Rope,
    selection: &Selection,
    replacements: &[Replacement],
) -> Option<Transaction> {
    let holds_typed = |it: &&Replacement| {
        let holds = it.range.end <= rope.len_chars() && rope.slice(it.range.clone()) == it.typed;
        if !holds {
            tracing::debug!(range = ?it.range, typed = it.typed, "abbreviation changed; left out");
        }
        holds
    };
    let replacements: Vec<Replacement> = replacements.iter().filter(holds_typed).cloned().collect();
    let apart = replacements.windows(2).all(|pair| pair[0].range.end <= pair[1].range.start);
    if replacements.is_empty() || !apart {
        return None;
    }
    let replacements = replacements.as_slice();
    let changes = replacements.iter().map(|it| {
        let text = (!it.text.is_empty()).then(|| Tendril::from(it.text.as_str()));
        (it.range.start, it.range.end, text)
    });
    let moved = selection.clone().transform(|mut range| {
        let head = moved_to(range.head, replacements);
        let anchor = moved_to(range.anchor, replacements);
        range.head = head.at;
        range.anchor = anchor.at;
        if let Some(cursor) = head.cursor {
            let back = head.at - cursor;
            range.head = cursor;
            if anchor.at == head.at {
                range.anchor -= back;
            }
        }
        range
    });
    Some(Transaction::change(rope, changes).with_selection(moved))
}

struct Moved {
    at: usize,
    /// Where the symbol puts a cursor that was at the end of its abbreviation.
    cursor: Option<usize>,
}

fn moved_to(pos: usize, replacements: &[Replacement]) -> Moved {
    let mut shift: isize = 0;
    for replacement in replacements {
        let Range { start, end } = replacement.range;
        if pos < start {
            break;
        }
        let new_start = start.saturating_add_signed(shift);
        let inserted = replacement.text.chars().count();
        if pos == start {
            return Moved { at: new_start, cursor: None };
        }
        let new_end = new_start + inserted;
        if pos < end {
            // Kept as far from the end as it was, so a block on the last char stays on it.
            return Moved { at: new_end.saturating_sub(end - pos).max(new_start), cursor: None };
        }
        if pos == end {
            let cursor = replacement.cursor.map(|at| new_start + at);
            return Moved { at: new_end, cursor };
        }
        shift += inserted as isize - (end - start) as isize;
    }
    Moved { at: pos.saturating_add_signed(shift), cursor: None }
}

#[cfg(test)]
mod tests;
