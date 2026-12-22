use std::sync::LazyLock;
use std::time::Duration;
use std::time::Instant;

use keydo_stdx::range::Range;
use regex::Regex;
use ropey::Rope;

use crate::mark::RevisionSalvage;
use crate::mark::SalvageEntry;
use crate::selection::Selection;
use crate::transaction::Assoc;
use crate::transaction::ChangeSet;
use crate::transaction::Transaction;
use crate::window::WindowId;

/// Stable identifier for a revision.
///
/// Within a single [`History`] instance, `RevisionId(n)` corresponds to the
/// position of the revision in the live storage `Vec`. Identity is storage, so
/// all reads are O(1) and there is no separate id→index map to maintain.
///
/// Outside the crate it only names a revision to compare against; edits are stamped with
/// [`EditorView::prepare`](crate::tui::widget::editor::movement::EditorView::prepare).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RevisionId(usize);

impl RevisionId {
    pub(crate) const ROOT: Self = Self(0);

    /// Position of this revision in the live storage `Vec`. Crate-internal —
    /// external code never needs to know the position; it holds and passes
    /// `RevisionId`s opaquely.
    #[cfg(test)]
    pub(crate) fn index(&self) -> usize {
        self.0
    }
}

/// Stores the text history of a buffer.
///
/// The history is a `Vec<Revision>` whose first entry is the synthetic root
/// (the empty starting state) and whose subsequent entries are the committed
/// edits. Each entry links to its parent and, when it has been undone and
/// re-edited past, to its last child — so the active undo spine and redo
/// chain are both walkable from the current revision. Revision identity equals
/// position in this Vec, so all reads are O(1) and there is no separate
/// id→index map.
///
/// A revision made by a window keeps that window's selection from before and after it.
///
/// The buffer is modified while the current revision is not the one last saved.
///
/// Limitations:
///  * Because delete transactions currently don't store the text that they delete, we also store an
///    inversion of the transaction.
///
/// Using time to navigate the history: <https://github.com/helix-editor/helix/pull/194>
#[derive(Debug)]
pub struct History {
    revisions: Vec<Revision>,
    current: usize,
    saved: RevisionId,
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
    /// Marks whose position this revision destroys in each direction. Two-sided because
    /// undo is itself an edit: the inversion deletes what the transaction inserted.
    mark_salvage: RevisionSalvage,
    selections: Option<RevisionSelections>,
    /// A save took this revision's text, so no later edit may coalesce into it.
    sealed: bool,
}

/// The selection of the window that made a revision, from just before and just after it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct RevisionSelections {
    pub(crate) window: WindowId,
    pub(crate) before: Selection,
    pub(crate) after: Selection,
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
                mark_salvage: RevisionSalvage::default(),
                selections: None,
                sealed: false,
            }],
            current: 0,
            saved: RevisionId::ROOT,
            mutation_epoch: 0,
        }
    }
}

/// How long after one typed edit the next can still join its undo step.
const TYPING_PAUSE: Duration = Duration::from_millis(700);

/// How [`History::commit`] places an edit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Join {
    /// A revision of its own.
    New,
    /// Into the current revision when typing may continue it: the same window made it no more
    /// than a typing pause ago, nothing came after it, no save took it, and neither edit deletes.
    /// Otherwise a revision of its own.
    Typing,
    /// Into the current revision, which the caller has checked [`History::can_amend`] allows.
    Amend,
}

impl History {
    /// Records `transaction`, made from `original_doc`, placed as `join` says; `salvage` holds
    /// the marks applying it destroyed. Returns the revision that holds it.
    pub(crate) fn commit(
        &mut self,
        transaction: &Transaction,
        original_doc: &Rope,
        selections: Option<RevisionSelections>,
        salvage: Vec<SalvageEntry>,
        join: Join,
    ) -> RevisionId {
        self.commit_at(transaction, original_doc, selections, salvage, join, Instant::now())
    }

    fn commit_at(
        &mut self,
        transaction: &Transaction,
        original_doc: &Rope,
        selections: Option<RevisionSelections>,
        salvage: Vec<SalvageEntry>,
        join: Join,
        timestamp: Instant,
    ) -> RevisionId {
        let fold = match join {
            Join::New => false,
            Join::Typing => self.can_coalesce(transaction, selections.as_ref(), timestamp),
            Join::Amend => {
                let foldable =
                    selections.as_ref().is_some_and(|own| self.can_amend(own.window, &own.before));
                debug_assert!(foldable, "an amendment needs a revision it may fold into");
                foldable
            }
        };
        if fold {
            if join == Join::Typing {
                self.revisions[self.current].timestamp = timestamp;
            }
            self.fold_into_current(transaction, original_doc, selections, salvage);
            return RevisionId(self.current);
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
            mark_salvage: RevisionSalvage { undo: salvage, redo: Vec::new() },
            selections,
            sealed: false,
        });
        self.current = new_index;
        self.mutation_epoch = self.mutation_epoch.saturating_add(1);
        new_id
    }

    /// Folds `transaction`, made from `original_doc`, into the current revision, so one undo
    /// takes back both. The revision keeps the selection from before its first edit and takes
    /// the one after this edit.
    fn fold_into_current(
        &mut self,
        transaction: &Transaction,
        original_doc: &Rope,
        selections: Option<RevisionSelections>,
        salvage: Vec<SalvageEntry>,
    ) {
        let current = &mut self.revisions[self.current];
        // Undo lands before the revision's first edit, so this edit's salvage is moved back
        // past it. The first edit's own salvage is replayed last and wins for a mark in both.
        let back = current.inversion.changes();
        let mut undo: Vec<SalvageEntry> = salvage
            .into_iter()
            .map(|entry| SalvageEntry {
                range: Range {
                    start: back.map_pos(entry.range.start, Assoc::Before),
                    end: back.map_pos(entry.range.end, Assoc::After),
                },
                ..entry
            })
            .collect();
        undo.append(&mut current.mark_salvage.undo);
        current.mark_salvage.undo = undo;
        current.transaction = current.transaction.clone().compose(transaction.clone());
        current.inversion = transaction.invert(original_doc).compose(current.inversion.clone());
        if let (Some(own), Some(latest)) = (current.selections.as_mut(), selections) {
            own.after = latest.after;
        }
        // Captured against the old inversion's text; the new one maps marks back instead.
        current.mark_salvage.redo.clear();
        if current.transaction.changes().is_empty() {
            self.retract_current();
        }
        self.mutation_epoch = self.mutation_epoch.saturating_add(1);
    }

    /// Steps back from the current revision, a leaf that changes nothing, so the history stands
    /// as if it was never made. The revision stays in the list, off the redo path, so no id is
    /// reused.
    fn retract_current(&mut self) {
        let retracted = self.current;
        let parent = self.revisions[retracted].parent;
        if self.revisions[parent.0].last_child == Some(RevisionId(retracted)) {
            // A retracted revision changes nothing, so it is never a redo target.
            let sibling = (1..retracted).rev().find(|&index| {
                let revision = &self.revisions[index];
                revision.parent == parent && !revision.transaction.changes().is_empty()
            });
            self.revisions[parent.0].last_child = sibling.map(RevisionId);
        }
        self.current = parent.0;
    }

    fn can_coalesce(
        &self,
        transaction: &Transaction,
        selections: Option<&RevisionSelections>,
        timestamp: Instant,
    ) -> bool {
        let last = &self.revisions[self.current];
        let Some(window) = selections.map(|own| own.window) else { return false };
        self.owned_by(window)
            && timestamp.saturating_duration_since(last.timestamp) <= TYPING_PAUSE
            && last.transaction.changes().has_no_deletes()
            && transaction.changes().has_no_deletes()
    }

    /// Whether the current revision is `window`'s to fold into: made there, nothing made after
    /// it, and no save took it.
    fn owned_by(&self, window: WindowId) -> bool {
        let current = &self.revisions[self.current];
        !self.at_root()
            && current.selections.as_ref().is_some_and(|own| own.window == window)
            && current.last_child.is_none()
            && !current.sealed
    }

    /// Whether [`Join::Amend`] may fold an edit by `window`, whose selection is `selection`, into
    /// the current revision: `window` owns it and left its selection there.
    pub(crate) fn can_amend(&self, window: WindowId, selection: &Selection) -> bool {
        self.owned_by(window)
            && self.revisions[self.current]
                .selections
                .as_ref()
                .is_some_and(|own| own.after == *selection)
    }

    #[inline]
    /// Record what applying this revision's transaction destroyed, for a later undo to
    /// replay. Replaces rather than appends: redo re-applies the same transaction and
    /// destroys the same marks.
    pub(crate) fn set_undo_salvage(&mut self, revision: RevisionId, salvage: Vec<SalvageEntry>) {
        self.revisions[revision.0].mark_salvage.undo = salvage;
    }

    /// Record what applying this revision's inversion destroyed, for a later redo to replay.
    #[inline]
    pub(crate) fn set_redo_salvage(&mut self, revision: RevisionId, salvage: Vec<SalvageEntry>) {
        self.revisions[revision.0].mark_salvage.redo = salvage;
    }

    #[inline]
    pub(crate) fn undo_salvage(&self, revision: RevisionId) -> &[SalvageEntry] {
        &self.revisions[revision.0].mark_salvage.undo
    }

    #[inline]
    pub(crate) fn redo_salvage(&self, revision: RevisionId) -> &[SalvageEntry] {
        &self.revisions[revision.0].mark_salvage.redo
    }

    #[inline]
    pub(crate) fn selections(&self, revision: RevisionId) -> Option<&RevisionSelections> {
        self.revisions[revision.0].selections.as_ref()
    }

    #[inline]
    pub fn current_revision(&self) -> RevisionId {
        RevisionId(self.current)
    }

    /// Whether the current revision is `revision` or one made after it on the same line of edits.
    pub fn descends_from(&self, revision: RevisionId) -> bool {
        let mut at = self.current;
        while at > revision.0 {
            at = self.revisions[at].parent.0;
        }
        at == revision.0
    }

    /// Seals the current revision for a save of its text, and returns it.
    pub(crate) fn seal_current(&mut self) -> RevisionId {
        self.revisions[self.current].sealed = true;
        RevisionId(self.current)
    }

    /// Records `revision` as the text on disk.
    pub(crate) fn mark_saved(&mut self, revision: RevisionId) {
        self.saved = revision;
    }

    #[inline]
    pub(crate) fn is_modified(&self) -> bool {
        self.current != self.saved.0
    }

    #[inline]
    pub const fn mutation_epoch(&self) -> u64 {
        self.mutation_epoch
    }

    #[inline]
    pub const fn at_root(&self) -> bool {
        self.current == 0
    }

    /// Borrow the inversion that [`History::commit_undo`] would apply, without
    /// advancing the cursor. Lets callers peek the text for pre-computation
    /// (e.g. deciding where to place the cursor on rollback) before deciding
    /// whether to commit. Pairs with [`History::commit_undo`] for atomic
    /// step-then-apply-then-commit patterns.
    pub(crate) fn peek_undo(&self) -> Option<&Transaction> {
        (!self.at_root()).then(|| &self.revisions[self.current].inversion)
    }

    /// Advance the cursor one step toward the root, returning `false` if already
    /// at the root. Caller is responsible for applying the inversion (or
    /// transaction) before invoking this if atomicity matters.
    pub(crate) fn commit_undo(&mut self) -> bool {
        if self.at_root() {
            return false;
        }
        let parent = self.revisions[self.current].parent.0;
        self.current = parent;
        self.mutation_epoch = self.mutation_epoch.saturating_add(1);
        true
    }

    /// Borrow the transaction that [`History::commit_redo`] would replay, without
    /// advancing the cursor. See [`History::peek_undo`].
    pub(crate) fn peek_redo(&self) -> Option<&Transaction> {
        let last_child = self.revisions[self.current].last_child?;
        Some(&self.revisions[last_child.0].transaction)
    }

    /// The revision [`History::commit_redo`] would move into, without
    /// advancing the cursor. Distinct from [`History::current_revision`],
    /// which is the revision being redone *away from*.
    pub(crate) fn peek_redo_revision(&self) -> Option<RevisionId> {
        self.revisions[self.current].last_child
    }

    /// Advance the cursor one step toward the tip. Returns `false` if there is
    /// no last child (i.e. no redo available).
    pub(crate) fn commit_redo(&mut self) -> bool {
        let Some(last_child) = self.revisions[self.current].last_child else {
            return false;
        };
        self.current = last_child.0;
        self.mutation_epoch = self.mutation_epoch.saturating_add(1);
        true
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
    use crate::mark::MarkId;

    const TYPIST: WindowId = 1;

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
        history.commit(&transaction1, &state.doc, None, Vec::new(), Join::New);
        transaction1.apply(&mut state.doc);
        assert_eq!("hello world!", state.doc);

        let transaction2 =
            Transaction::change(&state.doc, vec![(6, 11, Some("世界".into()))].into_iter());
        history.commit(&transaction2, &state.doc, None, Vec::new(), Join::New);
        transaction2.apply(&mut state.doc);
        assert_eq!("hello 世界!", state.doc);

        fn undo(history: &mut History, state: &mut State) {
            if let Some(inversion) = history.peek_undo().cloned() {
                history.commit_undo();
                inversion.apply(&mut state.doc);
            }
        }
        fn redo(history: &mut History, state: &mut State) {
            if let Some(txn) = history.peek_redo().cloned() {
                history.commit_redo();
                txn.apply(&mut state.doc);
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
            if let Some(inversion) = history.peek_undo().cloned() {
                history.commit_undo();
                inversion.apply(&mut state.doc);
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
            history.commit_at(&txn, &state.doc, None, Vec::new(), Join::New, instant);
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
        history.commit(&txn, &state.doc, None, Vec::new(), Join::New);
        txn.apply(&mut state.doc);
        assert_eq!("ab", state.doc);

        let Some(inv) = history.peek_undo().cloned() else { panic!("expected undo") };
        history.commit_undo();
        assert_eq!(inv.selection(), None);
        inv.apply(&mut state.doc);
        assert_eq!("", state.doc);

        let Some(replayed) = history.peek_redo().cloned() else { panic!("expected redo") };
        history.commit_redo();
        assert_eq!(replayed.selection(), None);
        replayed.apply(&mut state.doc);
        assert_eq!("ab", state.doc);
    }

    fn commit_change(
        history: &mut History,
        state: &mut State,
        change: crate::transaction::Change,
        instant: Instant,
        join: Join,
    ) -> RevisionId {
        let txn = Transaction::change(&state.doc, vec![change].into_iter());
        let post = Selection::point(
            state.selection.primary().cursor(state.doc.slice(..))
                + match &txn.changes().changes()[0] {
                    crate::transaction::Operation::Insert(s) => s.chars().count(),
                    _ => 0,
                },
        );
        let selections = RevisionSelections {
            window: TYPIST,
            before: state.selection.clone(),
            after: post.clone(),
        };
        let revision =
            history.commit_at(&txn, &state.doc, Some(selections), Vec::new(), join, instant);
        txn.apply(&mut state.doc);
        state.selection = post;
        revision
    }

    #[test]
    fn coalesce_breaks_between_windows() {
        let mut history = History::default();
        let t0 = Instant::now();
        let doc = Rope::from("");
        let txn = Transaction::change(&doc, [(0, 0, Some("a".into()))].into_iter());
        let by = |window: WindowId| RevisionSelections {
            window,
            before: Selection::point(0),
            after: Selection::point(1),
        };
        history.commit_at(&txn, &doc, Some(by(TYPIST)), Vec::new(), Join::Typing, t0);
        let doc = Rope::from("a");
        let txn = Transaction::change(&doc, [(1, 1, Some("b".into()))].into_iter());

        history.commit_at(&txn, &doc, Some(by(TYPIST + 1)), Vec::new(), Join::Typing, t0);

        assert_eq!(history.current_revision().index(), 2, "a revision each");
    }

    #[test]
    fn a_coalesced_revision_undoes_to_where_its_first_edit_started() {
        let mut history = History::default();
        let t0 = Instant::now();
        let mut doc = Rope::from("");
        let mut type_at = |history: &mut History, at: usize, text: &str, instant: Instant| {
            let txn = Transaction::change(&doc, [(at, at, Some(text.into()))].into_iter());
            let selections = RevisionSelections {
                window: TYPIST,
                before: Selection::point(at),
                after: Selection::point(at + 1),
            };
            history.commit_at(&txn, &doc, Some(selections), Vec::new(), Join::Typing, instant);
            txn.apply(&mut doc);
        };

        type_at(&mut history, 0, "h", t0);
        type_at(&mut history, 1, "i", t0 + std::time::Duration::from_millis(100));

        assert_eq!(history.current_revision().index(), 1, "one revision");
        let selections = history.selections(history.current_revision()).expect("recorded");
        assert_eq!(selections.before, Selection::point(0), "before the first edit");
        assert_eq!(selections.after, Selection::point(2), "after the last");
    }

    /// Inserts `text` at `at` in `doc` as `TYPIST`, the cursor going from `at` to after it.
    fn type_into(
        history: &mut History,
        doc: &mut Rope,
        at: usize,
        text: &str,
        join: Join,
        instant: Instant,
    ) -> RevisionId {
        let txn = Transaction::change(doc, [(at, at, Some(text.into()))].into_iter());
        let selections = RevisionSelections {
            window: TYPIST,
            before: Selection::point(at),
            after: Selection::point(at + text.chars().count()),
        };
        let revision = history.commit_at(&txn, doc, Some(selections), Vec::new(), join, instant);
        txn.apply(doc);
        revision
    }

    #[test]
    fn an_amendment_keeps_the_revisions_time_and_typing_moves_it() {
        let mut history = History::default();
        let mut doc = Rope::new();
        let t0 = Instant::now();
        let later = t0 + std::time::Duration::from_millis(100);
        let typed = type_into(&mut history, &mut doc, 0, "a", Join::Typing, t0);

        assert!(history.can_amend(TYPIST, &Selection::point(1)));
        assert_eq!(type_into(&mut history, &mut doc, 1, "b", Join::Amend, later), typed);
        assert_eq!(history.revisions[typed.0].timestamp, t0, "an amendment keeps the time");
        assert_eq!(type_into(&mut history, &mut doc, 2, "c", Join::Typing, later), typed);
        assert_eq!(history.revisions[typed.0].timestamp, later, "typing moves it");
        assert_eq!(doc, "abc");
    }

    #[test]
    fn a_saved_revision_is_not_folded_into() {
        let mut history = History::default();
        let mut doc = Rope::new();
        let t0 = Instant::now();
        let typed = type_into(&mut history, &mut doc, 0, "a", Join::Typing, t0);
        history.seal_current();

        assert!(!history.can_amend(TYPIST, &Selection::point(1)));
        assert_ne!(type_into(&mut history, &mut doc, 1, "b", Join::Typing, t0), typed);
    }

    #[test]
    fn folding_into_a_redone_revision_drops_its_redo_salvage() {
        let mut history = History::default();
        let mut doc = Rope::new();
        let t0 = Instant::now();
        let typed = type_into(&mut history, &mut doc, 0, "a", Join::Typing, t0);
        history.commit_undo();
        history.commit_redo();
        let entry =
            SalvageEntry { id: MarkId::next(), range: Range { start: 0, end: 0 }, generation: 0 };
        history.set_redo_salvage(typed, vec![entry]);

        assert_eq!(type_into(&mut history, &mut doc, 1, "b", Join::Typing, t0), typed);
        assert!(history.redo_salvage(typed).is_empty(), "captured against the old inversion");
    }

    /// Inserts `text` at `at` as `TYPIST`, then amends it away.
    fn type_and_take_back(history: &mut History, doc: &mut Rope, at: usize, text: &str) {
        let t = Instant::now();
        type_into(history, doc, at, text, Join::New, t);
        let len = text.chars().count();
        let txn = Transaction::change(doc, [(at, at + len, None)].into_iter());
        let selections = RevisionSelections {
            window: TYPIST,
            before: Selection::point(at + len),
            after: Selection::point(at),
        };
        history.commit_at(&txn, doc, Some(selections), Vec::new(), Join::Amend, t);
        txn.apply(doc);
    }

    #[test]
    fn an_amendment_that_cancels_its_revision_retracts_it() {
        let mut history = History::default();
        let mut doc = Rope::from("x");
        type_and_take_back(&mut history, &mut doc, 1, "a");
        type_and_take_back(&mut history, &mut doc, 1, "b");

        assert_eq!(history.current_revision(), RevisionId::ROOT);
        assert!(!history.is_modified());
        assert!(!history.commit_redo(), "nothing retracted is redone");
        assert_eq!(doc, "x");
    }

    #[test]
    fn retracting_after_an_undo_keeps_the_undone_revision_to_redo() {
        let mut history = History::default();
        let mut doc = Rope::from("x");
        let kept = type_into(&mut history, &mut doc, 1, "k", Join::New, Instant::now());
        let undo = history.peek_undo().expect("undoes").clone();
        assert!(history.commit_undo());
        undo.apply(&mut doc);
        type_and_take_back(&mut history, &mut doc, 1, "a");

        assert_eq!(history.current_revision(), RevisionId::ROOT);
        let redo = history.peek_redo().expect("redoes the kept revision").clone();
        assert!(history.commit_redo());
        redo.apply(&mut doc);
        assert_eq!(history.current_revision(), kept);
        assert_eq!(doc, "xk");
    }

    #[test]
    fn coalesce_merges_consecutive_inserts_within_window() {
        let mut history = History::default();
        let mut state = State { doc: Rope::from(""), selection: Selection::point(0) };

        let t0 = Instant::now();

        commit_change(&mut history, &mut state, (0, 0, Some("h".into())), t0, Join::Typing);
        commit_change(
            &mut history,
            &mut state,
            (1, 1, Some("i".into())),
            t0 + std::time::Duration::from_millis(100),
            Join::Typing,
        );
        commit_change(
            &mut history,
            &mut state,
            (2, 2, Some("!".into())),
            t0 + std::time::Duration::from_millis(200),
            Join::Typing,
        );
        assert_eq!("hi!", state.doc);
        assert_eq!(history.current_revision().index(), 1);

        let Some(combined) = history.peek_undo().cloned() else { panic!() };
        history.commit_undo();
        combined.apply(&mut state.doc);
        assert_eq!("", state.doc);
    }

    #[test]
    fn coalesce_breaks_when_parent_disallows_it() {
        let mut history = History::default();
        let mut state = State { doc: Rope::from(""), selection: Selection::point(0) };
        let t = Instant::now();

        commit_change(&mut history, &mut state, (0, 0, Some("a".into())), t, Join::Typing);
        assert_eq!(history.current_revision().index(), 1);

        state.selection = Selection::point(0);
        commit_change(&mut history, &mut state, (0, 0, Some("b".into())), t, Join::New);
        assert_eq!(history.current_revision().index(), 2);
        assert_eq!("ba", state.doc);
    }

    #[test]
    fn coalesce_breaks_on_delete() {
        let mut history = History::default();
        let mut state = State { doc: Rope::from("ab"), selection: Selection::point(2) };
        let t = Instant::now();

        let del = Transaction::change(&state.doc, vec![(0, 1, None)].into_iter());
        history.commit_at(&del, &state.doc, None, Vec::new(), Join::New, t);
        del.apply(&mut state.doc);
        state.selection = Selection::point(1);
        assert_eq!(history.current_revision().index(), 1);
        assert_eq!("b", state.doc);

        commit_change(&mut history, &mut state, (1, 1, Some("X".into())), t, Join::Typing);
        assert_eq!(history.current_revision().index(), 2);
        assert_eq!("bX", state.doc);
    }

    #[test]
    fn coalesce_breaks_after_window() {
        let mut history = History::default();
        let mut state = State { doc: Rope::from(""), selection: Selection::point(0) };
        let t = Instant::now();

        commit_change(&mut history, &mut state, (0, 0, Some("a".into())), t, Join::Typing);
        assert_eq!(history.current_revision().index(), 1);

        state.selection = Selection::point(1);
        commit_change(
            &mut history,
            &mut state,
            (1, 1, Some("b".into())),
            t + TYPING_PAUSE + std::time::Duration::from_millis(1),
            Join::Typing,
        );
        assert_eq!(history.current_revision().index(), 2);
        assert_eq!("ab", state.doc);
    }

    #[test]
    fn undoing_back_to_the_saved_revision_leaves_the_buffer_unmodified() {
        let mut history = History::default();
        let mut state = State { doc: Rope::from(""), selection: Selection::point(0) };
        let t = Instant::now();
        assert!(!history.is_modified(), "a fresh history matches what was loaded");

        commit_change(&mut history, &mut state, (0, 0, Some("a".into())), t, Join::New);
        let saved = history.seal_current();
        history.mark_saved(saved);
        assert!(!history.is_modified());

        commit_change(&mut history, &mut state, (1, 1, Some("b".into())), t, Join::New);
        assert!(history.is_modified());

        history.commit_undo();
        assert!(!history.is_modified());
        history.commit_undo();
        assert!(history.is_modified(), "the loaded text is no longer what is on disk");
    }

    #[test]
    fn typing_after_a_save_starts_a_new_revision() {
        let mut history = History::default();
        let mut state = State { doc: Rope::from(""), selection: Selection::point(0) };
        let t = Instant::now();

        commit_change(&mut history, &mut state, (0, 0, Some("a".into())), t, Join::Typing);
        let saved = history.seal_current();
        history.mark_saved(saved);
        commit_change(&mut history, &mut state, (1, 1, Some("b".into())), t, Join::Typing);

        assert_eq!(history.current_revision().index(), 2);
        assert!(history.is_modified());
    }

    #[test]
    fn an_edit_made_while_a_save_runs_leaves_the_buffer_modified() {
        let mut history = History::default();
        let mut state = State { doc: Rope::from(""), selection: Selection::point(0) };
        let t = Instant::now();

        commit_change(&mut history, &mut state, (0, 0, Some("a".into())), t, Join::Typing);
        let saving = history.seal_current();
        commit_change(&mut history, &mut state, (1, 1, Some("b".into())), t, Join::Typing);
        history.mark_saved(saving);

        assert!(history.is_modified());
    }

    #[test]
    fn coalesce_breaks_in_middle_of_redo_chain() {
        let mut history = History::default();
        let mut state = State { doc: Rope::from(""), selection: Selection::point(0) };
        let t = Instant::now();

        commit_change(&mut history, &mut state, (0, 0, Some("a".into())), t, Join::Typing);
        assert_eq!(history.current_revision().index(), 1);

        history.commit_undo();
        assert_eq!(history.current_revision().index(), 0);

        state.selection = Selection::point(0);
        commit_change(&mut history, &mut state, (0, 0, Some("b".into())), t, Join::Typing);
        assert_eq!(history.current_revision().index(), 2);
    }
}
