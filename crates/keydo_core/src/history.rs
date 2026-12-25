use std::time::Duration;
use std::time::Instant;

use keydo_stdx::range::Range;
use keydo_types::WindowId;
use ropey::Rope;

use crate::mark::RevisionSalvage;
use crate::mark::SalvageEntry;
use crate::selection::Selection;
use crate::transaction::Assoc;
use crate::transaction::ChangeSet;
use crate::transaction::Transaction;

/// Stable identifier for a revision.
///
/// Within a single [`History`] instance, `RevisionId(n)` corresponds to the
/// position of the revision in the live storage `Vec`. Identity is storage, so
/// all reads are O(1) and there is no separate id→index map to maintain.
///
/// Outside the crate it only names a revision to compare against; edits are stamped with
/// [`EditorView::prepare`](crate::tui::widget::editor::movement::EditorView::prepare).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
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
/// A revision made by a window keeps that window's selection from before and after it. A
/// retracted revision stays in the Vec only so no id is reused; undo and redo never reach it.
///
/// The buffer is modified while the current revision is not the one last saved.
///
/// Each revision stores its inversion, since a transaction does not keep the text it deletes.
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
    /// For a revision typing made, the epoch its last keystroke left the buffer at: typing
    /// continues it only while nothing else has changed the buffer since.
    typed_at: Option<u64>,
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
                typed_at: None,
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
    /// Typed text: into the current revision when typing made it and may continue it, else a
    /// revision of its own that later typing may continue. Typing continues a revision the same
    /// window typed no more than a typing pause ago when nothing has changed the buffer since, the
    /// window's selection is where that keystroke left it, no save took it, and this edit does
    /// not delete.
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
                let amendable = selections.as_ref().is_some_and(|own| self.can_amend(own.window));
                debug_assert!(amendable, "an amendment needs a revision it may fold into");
                amendable
            }
        };
        if fold {
            if join == Join::Typing {
                self.revisions[self.current].timestamp = timestamp;
            }
            let folded = self.current;
            let inversion = transaction.invert(original_doc);
            self.fold_into_current(transaction.clone(), inversion, selections, salvage);
            self.mutation_epoch = self.mutation_epoch.saturating_add(1);
            // Only an amendment can cancel a revision out; typing never deletes.
            debug_assert!(join != Join::Typing || self.current == folded);
            self.mark_typed(join);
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
            typed_at: None,
        });
        self.current = new_index;
        self.mutation_epoch = self.mutation_epoch.saturating_add(1);
        self.mark_typed(join);
        new_id
    }

    /// Ends the typing `window` was doing, so its next keystroke starts a revision of its own.
    pub(crate) fn end_typing(&mut self, window: WindowId) {
        let current = &mut self.revisions[self.current];
        if current.selections.as_ref().is_some_and(|own| own.window == window) {
            current.typed_at = None;
        }
    }

    /// Lets later typing continue the current revision when `join` typed into it.
    fn mark_typed(&mut self, join: Join) {
        if join == Join::Typing {
            self.revisions[self.current].typed_at = Some(self.mutation_epoch);
        }
    }

    /// Folds `transaction`, which `inversion` takes back, into the current revision, so one undo
    /// takes back both. The revision keeps the selection from before its first edit and takes
    /// the one after this edit.
    fn fold_into_current(
        &mut self,
        transaction: Transaction,
        inversion: Transaction,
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
        current.transaction = current.transaction.clone().compose(transaction);
        current.inversion = inversion.compose(current.inversion.clone());
        if let (Some(own), Some(latest)) = (current.selections.as_mut(), selections) {
            own.after = latest.after;
        }
        // Captured against the old inversion's text; the new one maps marks back instead.
        current.mark_salvage.redo.clear();
        if current.transaction.changes().is_empty() {
            self.retract_current();
        }
    }

    /// Folds the revisions `window` made since `since` into the last of them, so one undo takes
    /// back all of them. The current revision, and so the text at it, stays the same one. Stops
    /// short of a revision it may not amend, and of one that another revision, since undone, was
    /// made from. `since` may itself have been amended away.
    pub(crate) fn fold_since(&mut self, since: RevisionId, window: WindowId) {
        while self.can_amend(window) {
            let parent = self.revisions[self.current].parent;
            let into = &self.revisions[parent.0];
            let is_own = into.selections.as_ref().is_some_and(|own| own.window == window);
            if parent.0 <= since.0 || !is_own || into.sealed || self.sibling().is_some() {
                break;
            }
            let before = into.parent;
            self.revisions.swap(parent.0, self.current);
            self.revisions[self.current].last_child = None;
            if self.revisions[before.0].last_child == Some(parent) {
                self.revisions[before.0].last_child = Some(RevisionId(self.current));
            }
            // Left changing nothing, so that neither undo nor redo goes to it.
            let last = &mut self.revisions[parent.0];
            last.parent = before;
            let transaction = std::mem::take(&mut last.transaction);
            let inversion = std::mem::take(&mut last.inversion);
            let salvage = std::mem::take(&mut last.mark_salvage.undo);
            let selections = last.selections.take();
            self.fold_into_current(transaction, inversion, selections, salvage);
        }
    }

    /// Steps back from the current revision, a leaf that changes nothing, so the history stands
    /// as if it was never made. The revision stays in the list, off the redo path, so no id is
    /// reused.
    fn retract_current(&mut self) {
        let retracted = self.current;
        let parent = self.revisions[retracted].parent;
        if self.revisions[parent.0].last_child == Some(RevisionId(retracted)) {
            self.revisions[parent.0].last_child = self.sibling();
        }
        self.current = parent.0;
    }

    /// The last revision made from the same one as the current revision, before it. A retracted
    /// one changes nothing and does not count.
    fn sibling(&self) -> Option<RevisionId> {
        let parent = self.revisions[self.current].parent;
        let is_sibling = |&index: &usize| {
            let revision = &self.revisions[index];
            revision.parent == parent && !revision.transaction.changes().is_empty()
        };
        (parent.0 + 1..self.current).rev().find(is_sibling).map(RevisionId)
    }

    fn can_coalesce(
        &self,
        transaction: &Transaction,
        selections: Option<&RevisionSelections>,
        timestamp: Instant,
    ) -> bool {
        let last = &self.revisions[self.current];
        let Some(own) = selections else { return false };
        self.can_amend(own.window)
            && last.typed_at == Some(self.mutation_epoch)
            && last.selections.as_ref().is_some_and(|typed| typed.after == own.before)
            && timestamp.saturating_duration_since(last.timestamp) <= TYPING_PAUSE
            && transaction.changes().has_no_deletes()
    }

    /// Whether [`Join::Amend`] may fold an edit by `window` into the current revision: `window`
    /// made it, nothing was made after it, and no save took it.
    pub(crate) fn can_amend(&self, window: WindowId) -> bool {
        let current = &self.revisions[self.current];
        !self.at_root()
            && current.selections.as_ref().is_some_and(|own| own.window == window)
            && current.last_child.is_none()
            && !current.sealed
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
}

#[cfg(test)]
mod test {
    use super::*;
    use crate::mark::MarkId;

    const TYPIST: WindowId = WindowId::new(1);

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

        history.commit_at(&txn, &doc, Some(by(WindowId::new(2))), Vec::new(), Join::Typing, t0);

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
    fn typing_moves_the_revisions_time_and_an_amendment_keeps_it() {
        let mut history = History::default();
        let mut doc = Rope::new();
        let t0 = Instant::now();
        let later = t0 + std::time::Duration::from_millis(100);
        let typed = type_into(&mut history, &mut doc, 0, "a", Join::Typing, t0);
        assert_eq!(type_into(&mut history, &mut doc, 1, "b", Join::Typing, later), typed);
        assert_eq!(history.revisions[typed.0].timestamp, later, "typing moves it");

        assert!(history.can_amend(TYPIST));
        let latest = later + std::time::Duration::from_millis(100);
        assert_eq!(type_into(&mut history, &mut doc, 2, "c", Join::Amend, latest), typed);
        assert_eq!(history.revisions[typed.0].timestamp, later, "an amendment keeps the time");
        assert_eq!(doc, "abc");
    }

    #[test]
    fn typing_continues_only_what_typing_left_untouched() {
        let mut history = History::default();
        let mut doc = Rope::new();
        let t0 = Instant::now();
        let untyped = type_into(&mut history, &mut doc, 0, "a", Join::New, t0);
        assert_ne!(type_into(&mut history, &mut doc, 1, "b", Join::Typing, t0), untyped);

        let typed = history.current_revision();
        type_into(&mut history, &mut doc, 2, "c", Join::Amend, t0);
        assert_ne!(
            type_into(&mut history, &mut doc, 3, "d", Join::Typing, t0),
            typed,
            "an amendment ends the typing"
        );

        let typed = history.current_revision();
        history.commit_undo();
        history.commit_redo();
        assert_ne!(type_into(&mut history, &mut doc, 4, "e", Join::Typing, t0), typed);

        let typed = history.current_revision();
        assert_ne!(
            type_into(&mut history, &mut doc, 0, "f", Join::Typing, t0),
            typed,
            "the cursor moved away from where typing left it"
        );
        assert_eq!(doc, "fabcde");
    }

    #[test]
    fn a_saved_revision_is_not_folded_into() {
        let mut history = History::default();
        let mut doc = Rope::new();
        let t0 = Instant::now();
        let typed = type_into(&mut history, &mut doc, 0, "a", Join::Typing, t0);
        history.seal_current();

        assert!(!history.can_amend(TYPIST));
        assert_ne!(type_into(&mut history, &mut doc, 1, "b", Join::Typing, t0), typed);
    }

    #[test]
    fn revisions_are_folded_back_to_the_one_asked_for() {
        let mut history = History::default();
        let mut doc = Rope::new();
        let t0 = Instant::now();
        let since = type_into(&mut history, &mut doc, 0, "a", Join::New, t0);
        type_into(&mut history, &mut doc, 1, "b", Join::New, t0);
        type_into(&mut history, &mut doc, 2, "c", Join::New, t0);
        let last = type_into(&mut history, &mut doc, 3, "d", Join::New, t0);
        let epoch = history.mutation_epoch();

        history.fold_since(since, TYPIST);

        assert_eq!(history.current_revision(), last, "the text at it is the same");
        assert_eq!(history.mutation_epoch(), epoch, "the text is the same");
        let selections = history.selections(last).expect("recorded");
        assert_eq!(
            (&selections.before, &selections.after),
            (&Selection::point(1), &Selection::point(4))
        );
        history.commit_undo();
        assert_eq!(history.current_revision(), since);
        history.commit_redo();
        assert_eq!(history.current_revision(), last);
    }

    #[test]
    fn folding_since_a_revision_amended_away_leaves_what_came_before_it() {
        let mut history = History::default();
        let mut doc = Rope::new();
        let t0 = Instant::now();
        type_into(&mut history, &mut doc, 0, "a", Join::New, t0);
        let before = type_into(&mut history, &mut doc, 1, "b", Join::New, t0);
        type_and_take_back(&mut history, &mut doc, 2, "c");
        let since = RevisionId(history.revisions.len() - 1);

        history.fold_since(since, TYPIST);

        assert_eq!(history.current_revision(), before);
    }

    #[test]
    fn folding_stops_at_a_saved_revision_and_at_one_edited_twice() {
        let t0 = Instant::now();
        let folds = |prepare: fn(&mut History, &mut Rope, Instant)| {
            let mut history = History::default();
            let mut doc = Rope::new();
            type_into(&mut history, &mut doc, 0, "a", Join::New, t0);
            prepare(&mut history, &mut doc, t0);
            type_into(&mut history, &mut doc, 1, "b", Join::New, t0);
            history.fold_since(RevisionId::ROOT, TYPIST);
            history.revisions[history.current].parent == RevisionId::ROOT
        };

        assert!(folds(|_, _, _| {}));
        assert!(!folds(|history, _, _| {
            history.seal_current();
        }));
        assert!(!folds(|history, _, _| {
            let own = history.revisions[history.current].selections.as_mut();
            own.expect("recorded").window = WindowId::new(2);
        }));
        assert!(!folds(|history, doc, t0| {
            type_into(history, doc, 1, "x", Join::New, t0);
            history.commit_undo();
            doc.remove(1..2);
        }));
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

        assert_eq!(type_into(&mut history, &mut doc, 1, "b", Join::Amend, t0), typed);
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
    fn typing_continues_a_revision_that_deletes() {
        let mut history = History::default();
        let mut state = State { doc: Rope::from("ab"), selection: Selection::point(1) };
        let t = Instant::now();

        commit_change(&mut history, &mut state, (0, 1, None), t, Join::Typing);
        assert_eq!(history.current_revision().index(), 1);
        commit_change(&mut history, &mut state, (0, 0, Some("X".into())), t, Join::Typing);
        assert_eq!(history.current_revision().index(), 1);
        assert_eq!("Xb", state.doc);
    }

    #[test]
    fn typing_that_deletes_starts_a_revision() {
        let mut history = History::default();
        let mut state = State { doc: Rope::from("ab"), selection: Selection::point(2) };
        let t = Instant::now();

        commit_change(&mut history, &mut state, (2, 2, Some("c".into())), t, Join::New);
        commit_change(&mut history, &mut state, (0, 1, None), t, Join::Typing);
        assert_eq!(history.current_revision().index(), 2);
        assert_eq!("bc", state.doc);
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
