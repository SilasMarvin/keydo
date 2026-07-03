use std::sync::LazyLock;
use std::time::Duration;
use std::time::Instant;

use regex::Regex;
use ropey::Rope;

use crate::transaction::Assoc;
use crate::transaction::ChangeSet;
use crate::transaction::Transaction;

const MAX_HISTORY_EDITS: usize = 1000;

/// Stable identifier for a retained revision.
///
/// Within a single [`History`] instance, `RevisionId(n)` corresponds to the
/// position of the revision in the live storage `Vec`. Revisions that have been
/// dropped by compaction are no longer valid ids; callers that need to detect
/// that should rely on the `dropped` list returned from commit, not on guessing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RevisionId(pub(crate) usize);

impl RevisionId {
    pub const ROOT: Self = Self(0);
}

/// Stores the text history of a buffer.
///
/// The history is a contiguous `Vec<Revision>` of at most `MAX_HISTORY_EDITS +
/// 1` entries: the empty synthetic root followed by the active undo spine and
/// the active redo spine. Revision identity equals the position in this Vec,
/// so all reads are O(1) and there is no separate id→index map.
///
/// When the cap would be exceeded, the next commit `rebase`s the storage:
/// abandoned branches are discarded, the oldest entries along the active spine
/// are dropped, and a fresh synthetic empty root is inserted at position 0.
/// Existing revisions are *never* mutated; they are simply re-indexed into a
/// new Vec. The `dropped` ids returned from `commit_revision` let callers
/// (e.g. `Editor`) clean up per-view state without polling history internals.
///
/// Limitations:
///  * View-local state such as selections is intentionally not stored here; callers that need
///    cursor restoration must track it outside the shared buffer history.
///  * History is capped at `MAX_HISTORY_EDITS` retained edits along the active undo/redo spine.
///  * Because delete transactions currently don't store the text that they delete, we also store an
///    inversion of the transaction.
///
/// Using time to navigate the history: <https://github.com/helix-editor/helix/pull/194>
#[derive(Debug)]
pub struct History {
    revisions: Vec<Revision>,
    current: usize,
    mutation_epoch: u64,
}

/// A single point in history. See [History] for more information.
#[derive(Debug, Clone)]
struct Revision {
    parent: RevisionId,
    last_child: Option<RevisionId>,
    transaction: Transaction,
    inversion: Transaction,
    timestamp: Instant,
}

/// Outcome of a successful [`History::commit_revision`] call.
///
/// `new_revision` is the id of the revision that was just committed.
/// `dropped` lists the ids of revisions that were removed from history because
/// of the cap. Callers that keep per-revision view state (e.g. cursor
/// snapshots in `Editor`) should drop any entries keyed by these ids.
#[derive(Debug, Clone)]
pub struct CommitOutcome {
    pub new_revision: RevisionId,
    pub dropped: Vec<RevisionId>,
}

impl Default for History {
    fn default() -> Self {
        Self {
            revisions: vec![Revision {
                parent: RevisionId::ROOT,
                last_child: None,
                transaction: Transaction::from(ChangeSet::new("".into())),
                inversion: Transaction::from(ChangeSet::new("".into())),
                timestamp: Instant::now(),
            }],
            current: 0,
            mutation_epoch: 0,
        }
    }
}

impl History {
    pub fn commit_revision(
        &mut self,
        transaction: &Transaction,
        original_doc: &Rope,
        allow_coalesce: bool,
        coalesce_window: std::time::Duration,
    ) -> CommitOutcome {
        self.commit_revision_at_timestamp(
            transaction,
            original_doc,
            allow_coalesce,
            Instant::now(),
            coalesce_window,
        )
    }

    pub fn commit_revision_at_timestamp(
        &mut self,
        transaction: &Transaction,
        original_doc: &Rope,
        allow_coalesce: bool,
        timestamp: Instant,
        coalesce_window: std::time::Duration,
    ) -> CommitOutcome {
        if allow_coalesce && self.try_coalesce(transaction, timestamp, coalesce_window) {
            let old_transaction = self.revisions[self.current].transaction.clone();
            let old_inversion = self.revisions[self.current].inversion.clone();
            let new_inversion = transaction.invert(original_doc).compose(old_inversion);
            let current = &mut self.revisions[self.current];
            current.transaction = old_transaction.compose(transaction.clone());
            current.inversion = new_inversion;
            current.timestamp = timestamp;
            self.mutation_epoch = self.mutation_epoch.saturating_add(1);
            return CommitOutcome { new_revision: RevisionId(self.current), dropped: Vec::new() };
        }

        let new_index = self.revisions.len();
        let new_id = RevisionId(new_index);
        self.revisions[self.current].last_child = Some(new_id);
        self.revisions.push(Revision {
            parent: RevisionId(self.current),
            last_child: None,
            transaction: transaction.clone(),
            inversion: transaction.invert(original_doc),
            timestamp,
        });
        self.current = new_index;
        let dropped = self.rebase_if_over_cap();
        // After a rebase the just-pushed revision has a new position in the
        // rebased vec. Use that position as the public id so external state
        // keyed on it stays valid.
        let new_revision = RevisionId(self.current);
        self.mutation_epoch = self.mutation_epoch.saturating_add(1);
        CommitOutcome { new_revision, dropped }
    }

    fn try_coalesce(
        &self,
        transaction: &Transaction,
        timestamp: Instant,
        coalesce_window: std::time::Duration,
    ) -> bool {
        let last = &self.revisions[self.current];
        if self.at_root() {
            return false;
        }
        if last.last_child.is_some() {
            return false;
        }
        if timestamp.saturating_duration_since(last.timestamp) > coalesce_window {
            return false;
        }
        if !last.transaction.changes().has_no_deletes() {
            return false;
        }
        if !transaction.changes().has_no_deletes() {
            return false;
        }
        true
    }

    #[inline]
    pub fn current_revision(&self) -> RevisionId {
        RevisionId(self.current)
    }

    #[inline]
    pub const fn mutation_epoch(&self) -> u64 {
        self.mutation_epoch
    }

    #[inline]
    pub const fn at_root(&self) -> bool {
        self.current == 0
    }

    /// Returns the changes since the given revision composed into a transaction.
    /// Returns `None` if `revision` is not in the live history or if there are
    /// no changes between `revision` and the current revision.
    pub fn changes_since(&self, revision: RevisionId) -> Option<Transaction> {
        if revision.0 >= self.revisions.len() {
            return None;
        }
        let lca = self.lowest_common_ancestor(revision.0, self.current);
        let up = self.path_up(revision.0, lca);
        let down = self.path_up(self.current, lca);
        let up_txns = up.iter().rev().map(|&i| self.revisions[i].inversion.clone());
        let down_txns = down.iter().map(|&i| self.revisions[i].transaction.clone());

        down_txns.chain(up_txns).reduce(|acc, tx| tx.compose(acc))
    }

    pub fn undo_transaction(&self) -> Option<Transaction> {
        (!self.at_root()).then(|| self.revisions[self.current].inversion.clone())
    }

    pub fn undo(&mut self) -> Option<Transaction> {
        if self.at_root() {
            return None;
        }
        let parent = self.revisions[self.current].parent.0;
        let inversion = self.revisions[self.current].inversion.clone();
        self.current = parent;
        self.mutation_epoch = self.mutation_epoch.saturating_add(1);
        Some(inversion)
    }

    pub fn redo_transaction(&self) -> Option<(RevisionId, Transaction)> {
        let last_child = self.revisions[self.current].last_child?;
        Some((last_child, self.revisions[last_child.0].transaction.clone()))
    }

    pub fn redo(&mut self) -> Option<Transaction> {
        let last_child = self.revisions[self.current].last_child?;
        self.current = last_child.0;
        self.mutation_epoch = self.mutation_epoch.saturating_add(1);
        Some(self.revisions[last_child.0].transaction.clone())
    }

    pub fn last_edit_pos(&self) -> Option<usize> {
        let current_revision = &self.revisions[self.current];
        let (_from, to, _fragment) = current_revision.transaction.changes_iter().next()?;
        Some(current_revision.transaction.changes().map_pos(to, Assoc::After))
    }

    fn lowest_common_ancestor(&self, mut a: usize, mut b: usize) -> usize {
        use std::collections::HashSet;
        let mut a_path_set = HashSet::new();
        let mut b_path_set = HashSet::new();
        loop {
            a_path_set.insert(a);
            b_path_set.insert(b);
            if a_path_set.contains(&b) {
                return b;
            }
            if b_path_set.contains(&a) {
                return a;
            }
            a = self.revisions[a].parent.0;
            b = self.revisions[b].parent.0;
        }
    }

    fn path_up(&self, mut n: usize, a: usize) -> Vec<usize> {
        let mut path = Vec::new();
        while n != a {
            path.push(n);
            n = self.revisions[n].parent.0;
        }
        path
    }

    fn jump_to(&mut self, to: usize) -> Vec<Transaction> {
        if to >= self.revisions.len() {
            return Vec::new();
        }
        let lca = self.lowest_common_ancestor(self.current, to);
        let up = self.path_up(self.current, lca);
        let down = self.path_up(to, lca);
        if self.current != to {
            self.mutation_epoch = self.mutation_epoch.saturating_add(1);
        }
        self.current = to;
        let up_txns = up.iter().map(|&i| self.revisions[i].inversion.clone());
        let down_txns = down.iter().rev().map(|&i| self.revisions[i].transaction.clone());
        up_txns.chain(down_txns).collect()
    }

    fn jump_backward(&mut self, delta: usize) -> Vec<Transaction> {
        let target = self.current.saturating_sub(delta);
        self.jump_to(target)
    }

    fn jump_forward(&mut self, delta: usize) -> Vec<Transaction> {
        let target = self.current.saturating_add(delta).min(self.revisions.len() - 1);
        self.jump_to(target)
    }

    fn revision_closer_to_instant(&self, i: usize, instant: Instant) -> usize {
        let dur_im1 = instant.duration_since(self.revisions[i - 1].timestamp);
        let dur_i = self.revisions[i].timestamp.duration_since(instant);
        use std::cmp::Ordering::*;
        match dur_im1.cmp(&dur_i) {
            Less => i - 1,
            Equal | Greater => i,
        }
    }

    fn jump_instant(&mut self, instant: Instant) -> Vec<Transaction> {
        let search_result = self.revisions.binary_search_by(|rev| rev.timestamp.cmp(&instant));
        let revision_index = match search_result {
            Ok(revision_index) => revision_index,
            Err(insert_point) => match insert_point {
                0 => 0,
                n if n == self.revisions.len() => n - 1,
                i => self.revision_closer_to_instant(i, instant),
            },
        };
        self.jump_to(revision_index)
    }

    fn jump_duration_backward(&mut self, duration: Duration) -> Vec<Transaction> {
        match self.revisions[self.current].timestamp.checked_sub(duration) {
            Some(instant) => self.jump_instant(instant),
            None => self.jump_to(0),
        }
    }

    fn jump_duration_forward(&mut self, duration: Duration) -> Vec<Transaction> {
        match self.revisions[self.current].timestamp.checked_add(duration) {
            Some(instant) => self.jump_instant(instant),
            None => self.jump_to(self.revisions.len() - 1),
        }
    }

    pub fn earlier(&mut self, uk: UndoKind) -> Vec<Transaction> {
        use UndoKind::*;
        match uk {
            Steps(n) => self.jump_backward(n),
            TimePeriod(d) => self.jump_duration_backward(d),
        }
    }

    pub fn later(&mut self, uk: UndoKind) -> Vec<Transaction> {
        use UndoKind::*;
        match uk {
            Steps(n) => self.jump_forward(n),
            TimePeriod(d) => self.jump_duration_forward(d),
        }
    }

    /// Compact the active undo/redo spine into a fresh `Vec`, dropping the
    /// oldest entries along the spine and any abandoned branches. Returns the
    /// list of dropped revision ids so callers can invalidate their per-revision
    /// view state.
    ///
    /// Cost: O(n) where n is the size of the active spine. Only called when
    /// the active spine exceeds the cap, so once per ~`MAX_HISTORY_EDITS`
    /// commits.
    fn rebase_if_over_cap(&mut self) -> Vec<RevisionId> {
        if self.revisions.len() <= MAX_HISTORY_EDITS + 1 {
            return Vec::new();
        }

        // Build the active undo spine as old indices: [root, ..., current].
        let mut spine: Vec<usize> = Vec::with_capacity(self.revisions.len());
        let mut cursor = self.current;
        spine.push(cursor);
        while cursor != 0 {
            cursor = self.revisions[cursor].parent.0;
            spine.push(cursor);
        }
        spine.reverse();

        // Append the active redo chain (excluding current): [child, ..., head].
        let mut redo: Vec<usize> = Vec::new();
        cursor = self.current;
        while let Some(child) = self.revisions[cursor].last_child {
            cursor = child.0;
            redo.push(cursor);
        }
        spine.extend(redo);

        // Drop the oldest entries. `self.current` is always kept because it is
        // included in `spine` and we never drop more than `spine.len() -
        // MAX_HISTORY_EDITS - 1` entries, which is bounded by the number of
        // ancestors of `self.current`.
        let keep_from = spine.len().saturating_sub(MAX_HISTORY_EDITS + 1);
        let kept = &spine[keep_from..];
        let dropped: Vec<RevisionId> =
            spine[..keep_from].iter().map(|&old_idx| RevisionId(old_idx)).collect();

        let empty = Transaction::from(ChangeSet::new("".into()));
        let mut new_revisions: Vec<Revision> = Vec::with_capacity(kept.len());

        for (new_idx, &old_idx) in kept.iter().enumerate() {
            let mut revision = self.revisions[old_idx].clone();
            if new_idx == 0 {
                // New synthetic root: empty transaction, parent self.
                revision.parent = RevisionId(0);
                revision.transaction = empty.clone();
                revision.inversion = empty.clone();
            } else {
                revision.parent = RevisionId(new_idx - 1);
            }
            revision.last_child =
                if new_idx + 1 < kept.len() { Some(RevisionId(new_idx + 1)) } else { None };
            new_revisions.push(revision);
        }

        let new_current =
            kept.iter().position(|&i| i == self.current).expect("current is always retained");
        self.revisions = new_revisions;
        self.current = new_current;
        dropped
    }
}

/// Whether to undo by a number of edits or a duration of time.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum UndoKind {
    Steps(usize),
    TimePeriod(std::time::Duration),
}

/// A subset of systemd.time time span syntax units.
const TIME_UNITS: &[(&[&str], &str, u64)] = &[
    (&["seconds", "second", "sec", "s"], "seconds", 1),
    (&["minutes", "minute", "min", "m"], "minutes", 60),
    (&["hours", "hour", "hr", "h"], "hours", 60 * 60),
    (&["days", "day", "d"], "days", 24 * 60 * 60),
];

/// Checks if the duration input can be turned into a valid duration. It must be a
/// positive integer and denote the [unit of time.](`TIME_UNITS`)
/// Examples of valid durations:
///  * `5 sec`
///  * `5 min`
///  * `5 hr`
///  * `5 days`
static DURATION_VALIDATION_REGEX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(?:\d+\s*[a-z]+\s*)+$").unwrap());

/// Captures both the number and unit as separate capture groups.
static NUMBER_UNIT_REGEX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(\d+)\s*([a-z]+)").unwrap());

/// Parse a string (e.g. "5 sec") and try to convert it into a [`Duration`].
fn parse_human_duration(s: &str) -> Result<Duration, String> {
    if !DURATION_VALIDATION_REGEX.is_match(s) {
        return Err("duration should be composed \
        of positive integers followed by time units"
            .to_string());
    }

    let mut specified = [false; TIME_UNITS.len()];
    let mut seconds = 0u64;
    for cap in NUMBER_UNIT_REGEX.captures_iter(s) {
        let (n, unit_str) = (&cap[1], &cap[2]);

        let n: u64 = n.parse().map_err(|_| format!("integer too large: {}", n))?;

        let time_unit = TIME_UNITS
            .iter()
            .enumerate()
            .find(|(_, (forms, _, _))| forms.iter().any(|f| f == &unit_str));

        if let Some((i, (_, unit, mul))) = time_unit {
            if specified[i] {
                return Err(format!("{} specified more than once", unit));
            }
            specified[i] = true;

            let new_seconds = n.checked_mul(*mul).and_then(|s| seconds.checked_add(s));
            match new_seconds {
                Some(ns) => seconds = ns,
                None => return Err("duration too large".to_string()),
            }
        } else {
            return Err(format!("incorrect time unit: {}", unit_str));
        }
    }

    Ok(Duration::from_secs(seconds))
}

impl std::str::FromStr for UndoKind {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let s = s.trim();
        if s.is_empty() {
            Ok(Self::Steps(1usize))
        } else if let Ok(n) = s.parse::<usize>() {
            Ok(UndoKind::Steps(n))
        } else {
            Ok(Self::TimePeriod(parse_human_duration(s)?))
        }
    }
}

#[cfg(test)]
mod test {
    use super::*;
    use crate::selection::Selection;

    #[derive(Debug, Clone)]
    struct State {
        doc: Rope,
        selection: Selection,
    }

    #[test]
    fn test_undo_redo() {
        let mut history = History::default();
        let doc = Rope::from("hello");
        let mut state = State { doc, selection: Selection::point(0) };

        let transaction1 =
            Transaction::change(&state.doc, vec![(5, 5, Some(" world!".into()))].into_iter());
        history.commit_revision(&transaction1, &state.doc, false, std::time::Duration::ZERO);
        transaction1.apply(&mut state.doc);
        assert_eq!("hello world!", state.doc);

        let transaction2 =
            Transaction::change(&state.doc, vec![(6, 11, Some("世界".into()))].into_iter());
        history.commit_revision(&transaction2, &state.doc, false, std::time::Duration::ZERO);
        transaction2.apply(&mut state.doc);
        assert_eq!("hello 世界!", state.doc);

        fn undo(history: &mut History, state: &mut State) {
            if let Some(transaction) = history.undo() {
                transaction.apply(&mut state.doc);
            }
        }
        fn redo(history: &mut History, state: &mut State) {
            if let Some(transaction) = history.redo() {
                transaction.apply(&mut state.doc);
            }
        }

        undo(&mut history, &mut state);
        assert_eq!("hello world!", state.doc);
        redo(&mut history, &mut state);
        assert_eq!("hello 世界!", state.doc);
        undo(&mut history, &mut state);
        undo(&mut history, &mut state);
        assert_eq!("hello", state.doc);

        undo(&mut history, &mut state);
        assert_eq!("hello", state.doc);
    }

    #[test]
    fn test_earlier_later() {
        let mut history = History::default();
        let doc = Rope::from("a\n");
        let mut state = State { doc, selection: Selection::point(0) };

        fn undo(history: &mut History, state: &mut State) {
            if let Some(transaction) = history.undo() {
                transaction.apply(&mut state.doc);
            }
        }

        fn earlier(history: &mut History, state: &mut State, uk: UndoKind) {
            for txn in history.earlier(uk) {
                txn.apply(&mut state.doc);
            }
        }

        fn later(history: &mut History, state: &mut State, uk: UndoKind) {
            for txn in history.later(uk) {
                txn.apply(&mut state.doc);
            }
        }

        fn commit_change(
            history: &mut History,
            state: &mut State,
            change: crate::transaction::Change,
            instant: Instant,
        ) {
            let txn = Transaction::change(&state.doc, vec![change].into_iter());
            history.commit_revision_at_timestamp(
                &txn,
                &state.doc,
                false,
                instant,
                std::time::Duration::ZERO,
            );
            txn.apply(&mut state.doc);
        }

        let t0 = Instant::now();
        let t = |n| t0.checked_add(Duration::from_secs(n)).unwrap();

        commit_change(&mut history, &mut state, (1, 1, Some(" b".into())), t(0));
        assert_eq!("a b\n", state.doc);

        commit_change(&mut history, &mut state, (3, 3, Some(" c".into())), t(10));
        assert_eq!("a b c\n", state.doc);

        commit_change(&mut history, &mut state, (5, 5, Some(" d".into())), t(20));
        assert_eq!("a b c d\n", state.doc);

        undo(&mut history, &mut state);
        assert_eq!("a b c\n", state.doc);

        commit_change(&mut history, &mut state, (5, 5, Some(" e".into())), t(30));
        assert_eq!("a b c e\n", state.doc);

        undo(&mut history, &mut state);
        undo(&mut history, &mut state);
        assert_eq!("a b\n", state.doc);

        commit_change(&mut history, &mut state, (1, 3, None), t(40));
        assert_eq!("a\n", state.doc);

        commit_change(&mut history, &mut state, (1, 1, Some(" f".into())), t(50));
        assert_eq!("a f\n", state.doc);

        use UndoKind::*;

        earlier(&mut history, &mut state, Steps(3));
        assert_eq!("a b c d\n", state.doc);

        later(&mut history, &mut state, TimePeriod(Duration::new(20, 0)));
        assert_eq!("a\n", state.doc);

        earlier(&mut history, &mut state, TimePeriod(Duration::new(19, 0)));
        assert_eq!("a b c d\n", state.doc);

        earlier(&mut history, &mut state, TimePeriod(Duration::new(10000, 0)));
        assert_eq!("a\n", state.doc);

        later(&mut history, &mut state, Steps(50));
        assert_eq!("a f\n", state.doc);

        earlier(&mut history, &mut state, Steps(4));
        assert_eq!("a b c\n", state.doc);

        later(&mut history, &mut state, TimePeriod(Duration::new(1, 0)));
        assert_eq!("a b c\n", state.doc);

        later(&mut history, &mut state, TimePeriod(Duration::new(5, 0)));
        assert_eq!("a b c d\n", state.doc);

        later(&mut history, &mut state, TimePeriod(Duration::new(6, 0)));
        assert_eq!("a b c e\n", state.doc);

        later(&mut history, &mut state, Steps(1));
        assert_eq!("a\n", state.doc);
    }

    #[test]
    fn test_parse_undo_kind() {
        use UndoKind::*;

        assert_eq!("".parse(), Ok(Steps(1)));
        assert_eq!("1".parse(), Ok(Steps(1)));
        assert_eq!("  16 ".parse(), Ok(Steps(16)));

        let validation_err = Err("duration should be composed \
         of positive integers followed by time units"
            .to_string());
        assert_eq!("  16 33".parse::<UndoKind>(), validation_err);
        assert_eq!("  seconds 22  ".parse::<UndoKind>(), validation_err);
        assert_eq!("  -4 m".parse::<UndoKind>(), validation_err);
        assert_eq!("5s 3".parse::<UndoKind>(), validation_err);

        assert_eq!(
            "18446744073709551616minutes".parse::<UndoKind>(),
            Err("integer too large: 18446744073709551616".to_string())
        );
        assert_eq!(
            "1 millennium".parse::<UndoKind>(),
            Err("incorrect time unit: millennium".to_string())
        );
        assert_eq!(
            "2 seconds 6s".parse::<UndoKind>(),
            Err("seconds specified more than once".to_string())
        );

        assert_eq!("4s".parse::<UndoKind>(), Ok(TimePeriod(Duration::from_secs(4))));
        assert_eq!("2m".parse::<UndoKind>(), Ok(TimePeriod(Duration::from_secs(120))));
        assert_eq!("5h".parse::<UndoKind>(), Ok(TimePeriod(Duration::from_secs(5 * 60 * 60))));
        assert_eq!("3d".parse::<UndoKind>(), Ok(TimePeriod(Duration::from_secs(3 * 24 * 60 * 60))));
        assert_eq!("1m30s".parse::<UndoKind>(), Ok(TimePeriod(Duration::from_secs(90))));
        assert_eq!("1m 20 seconds".parse::<UndoKind>(), Ok(TimePeriod(Duration::from_secs(80))));
        assert_eq!(
            "  2 minute 1day".parse::<UndoKind>(),
            Ok(TimePeriod(Duration::from_secs(24 * 60 * 60 + 2 * 60)))
        );
        assert_eq!(
            "3 d 2hour 5 minutes 30sec".parse::<UndoKind>(),
            Ok(TimePeriod(Duration::from_secs(3 * 24 * 60 * 60 + 2 * 60 * 60 + 5 * 60 + 30)))
        );

        assert_eq!(
            "18446744073709551615minutes".parse::<UndoKind>(),
            Err("duration too large".to_string())
        );
        assert_eq!(
            "1 minute 18446744073709551615 seconds".parse::<UndoKind>(),
            Err("duration too large".to_string())
        );
    }

    #[test]
    fn undo_redo_transactions_do_not_capture_selection() {
        let mut history = History::default();
        let doc = Rope::from("");
        let mut state = State { doc, selection: Selection::point(0) };

        let txn = Transaction::change(&state.doc, vec![(0, 0, Some("ab".into()))].into_iter());
        history.commit_revision(&txn, &state.doc, false, std::time::Duration::ZERO);
        txn.apply(&mut state.doc);
        assert_eq!("ab", state.doc);

        let Some(inv) = history.undo() else { panic!("expected undo") };
        assert_eq!(inv.selection(), None);
        inv.apply(&mut state.doc);
        assert_eq!("", state.doc);

        let Some(replayed) = history.redo() else { panic!("expected redo") };
        assert_eq!(replayed.selection(), None);
        replayed.apply(&mut state.doc);
        assert_eq!("ab", state.doc);
    }

    fn commit_change(
        history: &mut History,
        state: &mut State,
        change: crate::transaction::Change,
        instant: Instant,
        window: std::time::Duration,
        allow_coalesce: bool,
    ) -> CommitOutcome {
        let txn = Transaction::change(&state.doc, vec![change].into_iter());
        let post = Selection::point(
            state.selection.primary().cursor(state.doc.slice(..))
                + match &txn.changes().changes()[0] {
                    crate::transaction::Operation::Insert(s) => s.chars().count(),
                    _ => 0,
                },
        );
        let outcome =
            history.commit_revision_at_timestamp(&txn, &state.doc, allow_coalesce, instant, window);
        txn.apply(&mut state.doc);
        state.selection = post;
        outcome
    }

    #[test]
    fn coalesce_merges_consecutive_inserts_within_window() {
        let mut history = History::default();
        let mut state = State { doc: Rope::from(""), selection: Selection::point(0) };

        let t0 = Instant::now();
        let window = std::time::Duration::from_secs(1);

        commit_change(&mut history, &mut state, (0, 0, Some("h".into())), t0, window, true);
        commit_change(
            &mut history,
            &mut state,
            (1, 1, Some("i".into())),
            t0 + std::time::Duration::from_millis(100),
            window,
            true,
        );
        commit_change(
            &mut history,
            &mut state,
            (2, 2, Some("!".into())),
            t0 + std::time::Duration::from_millis(200),
            window,
            true,
        );
        assert_eq!("hi!", state.doc);
        assert_eq!(history.current_revision().0, 1);

        let Some(combined) = history.undo() else { panic!() };
        combined.apply(&mut state.doc);
        assert_eq!("", state.doc);
    }

    #[test]
    fn coalesce_breaks_when_parent_disallows_it() {
        let mut history = History::default();
        let mut state = State { doc: Rope::from(""), selection: Selection::point(0) };
        let window = std::time::Duration::from_secs(1);
        let t = Instant::now();

        commit_change(&mut history, &mut state, (0, 0, Some("a".into())), t, window, true);
        assert_eq!(history.current_revision().0, 1);

        state.selection = Selection::point(0);
        commit_change(&mut history, &mut state, (0, 0, Some("b".into())), t, window, false);
        assert_eq!(history.current_revision().0, 2);
        assert_eq!("ba", state.doc);
    }

    #[test]
    fn coalesce_breaks_on_delete() {
        let mut history = History::default();
        let mut state = State { doc: Rope::from("ab"), selection: Selection::point(2) };
        let window = std::time::Duration::from_secs(1);
        let t = Instant::now();

        let del = Transaction::change(&state.doc, vec![(0, 1, None)].into_iter());
        history.commit_revision_at_timestamp(&del, &state.doc, false, t, window);
        del.apply(&mut state.doc);
        state.selection = Selection::point(1);
        assert_eq!(history.current_revision().0, 1);
        assert_eq!("b", state.doc);

        commit_change(&mut history, &mut state, (1, 1, Some("X".into())), t, window, true);
        assert_eq!(history.current_revision().0, 2);
        assert_eq!("bX", state.doc);
    }

    #[test]
    fn coalesce_breaks_after_window() {
        let mut history = History::default();
        let mut state = State { doc: Rope::from(""), selection: Selection::point(0) };
        let window = std::time::Duration::from_millis(50);
        let t = Instant::now();

        commit_change(&mut history, &mut state, (0, 0, Some("a".into())), t, window, true);
        assert_eq!(history.current_revision().0, 1);

        state.selection = Selection::point(1);
        commit_change(
            &mut history,
            &mut state,
            (1, 1, Some("b".into())),
            t + std::time::Duration::from_millis(500),
            window,
            true,
        );
        assert_eq!(history.current_revision().0, 2);
        assert_eq!("ab", state.doc);
    }

    #[test]
    fn coalesce_breaks_in_middle_of_redo_chain() {
        let mut history = History::default();
        let mut state = State { doc: Rope::from(""), selection: Selection::point(0) };
        let window = std::time::Duration::from_secs(1);
        let t = Instant::now();

        commit_change(&mut history, &mut state, (0, 0, Some("a".into())), t, window, true);
        assert_eq!(history.current_revision().0, 1);

        let _ = history.undo();
        assert_eq!(history.current_revision().0, 0);

        state.selection = Selection::point(0);
        commit_change(&mut history, &mut state, (0, 0, Some("b".into())), t, window, true);
        assert_eq!(history.current_revision().0, 2);
    }

    #[test]
    fn history_caps_undo_depth_at_one_thousand_edits() {
        let mut history = History::default();
        let mut state = State { doc: Rope::from(""), selection: Selection::point(0) };
        let t0 = Instant::now();

        for i in 0..1005 {
            let pos = state.doc.len_chars();
            commit_change(
                &mut history,
                &mut state,
                (pos, pos, Some("a".into())),
                t0 + Duration::from_millis(i as u64),
                Duration::ZERO,
                false,
            );
        }

        let actual = state.doc.len_chars();
        assert_eq!(actual, 1005);
        // After compaction, the current revision is at the last position in the
        // rebased history (cap is MAX_HISTORY_EDITS).
        assert_eq!(history.current_revision().0, MAX_HISTORY_EDITS);

        for remaining in (5..1005).rev() {
            let txn = history.undo().expect("edit should still be retained");
            assert!(txn.apply(&mut state.doc));
            assert_eq!(state.doc.len_chars(), remaining);
        }

        assert!(history.at_root());
        assert_eq!(state.doc.len_chars(), 5);
        assert!(history.undo().is_none());
    }

    #[test]
    fn history_prunes_abandoned_branches_when_capped() {
        let mut history = History::default();
        let mut state = State { doc: Rope::from(""), selection: Selection::point(0) };
        let t0 = Instant::now();

        commit_change(
            &mut history,
            &mut state,
            (0, 0, Some("a".into())),
            t0,
            Duration::ZERO,
            false,
        );
        commit_change(
            &mut history,
            &mut state,
            (1, 1, Some("b".into())),
            t0 + Duration::from_millis(1),
            Duration::ZERO,
            false,
        );
        let undo = history.undo().expect("undo branch point");
        assert!(undo.apply(&mut state.doc));
        state.selection = Selection::point(state.doc.len_chars());
        commit_change(
            &mut history,
            &mut state,
            (1, 1, Some("c".into())),
            t0 + Duration::from_millis(2),
            Duration::ZERO,
            false,
        );

        let mut last_outcome: Option<CommitOutcome> = None;
        for i in 0..1000 {
            let pos = state.doc.len_chars();
            last_outcome = Some(commit_change(
                &mut history,
                &mut state,
                (pos, pos, Some("x".into())),
                t0 + Duration::from_millis(10 + i as u64),
                Duration::ZERO,
                false,
            ));
        }

        // After compaction the live vec is bounded by the cap. The current
        // revision id is a position in that bounded vec, so it is itself
        // bounded. This is the externally observable sign that abandoned
        // branches and excess spine were dropped.
        assert!(history.current_revision().0 <= MAX_HISTORY_EDITS);
        assert!(last_outcome.is_some());
        // The very last commit still has a valid id (rebase may have happened
        // earlier in the loop; we just verify the commit outcome is sane).
        assert_eq!(
            last_outcome.as_ref().map(|o| o.new_revision.0),
            Some(history.current_revision().0)
        );
    }
}
