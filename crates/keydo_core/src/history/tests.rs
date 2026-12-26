use keydo_stdx::range::Range;

use super::*;
use crate::mark::MarkId;
use crate::mark::MarkOptions;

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
    let selections =
        RevisionSelections { window: TYPIST, before: state.selection.clone(), after: post.clone() };
    let revision = history.commit_at(&txn, &state.doc, Some(selections), Vec::new(), join, instant);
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
    let entry = SalvageEntry {
        id: MarkId::next(),
        range: Range { start: 0, end: 0 },
        generation: 0,
        opts: MarkOptions::new(),
        hidden: false,
    };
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
