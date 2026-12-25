//! The leading whitespace auto-indent puts in, and when it is emptied again.

use ropey::Rope;
use ropey::RopeSlice;
use smallvec::SmallVec;

use crate::line_ending::line_end_char_index;
use crate::mode::ModeId;
use crate::selection::Selection;
use crate::transaction::Assoc;
use crate::transaction::ChangeSet;
use crate::transaction::Operation;
use crate::transaction::Transaction;

/// The leading whitespace auto-indent put in at an editor's cursors, on lines only dedenting has
/// touched since: emptied when its insert session ends or a typed or auto-indenting edit lands on
/// another line.
#[derive(Debug, Default)]
pub(crate) struct AutoIndent {
    /// The buffer epoch the spans are measured at; the record is void at any other.
    epoch: u64,
    /// Each a line's whole text, `line_start..line_end`, all spaces and tabs.
    pub(super) spans: SmallVec<[(usize, usize); 1]>,
    /// The mode the editor first settled in after the newest span went in; settling in another
    /// ends the session.
    session_mode: Option<ModeId>,
}

/// What an edit does with the indentation of lines holding nothing else.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BlankLines {
    /// Leaves it alone.
    Keep,
    /// Empties the auto-indented lines it leaves behind, as typing does.
    Trim,
    /// Trims, and auto-indents the lines it leaves cursors on, as Enter does.
    Indent,
}

impl AutoIndent {
    /// Carries the record through this editor's edit of `changes`, measured at `base_epoch`,
    /// which left `text` at `epoch` and `selection` on it. A record measured at another epoch is
    /// dropped first. A span shrinks with deletions inside it, and is dropped when any other
    /// change reaches inside it or when it no longer spans its whole line. With `auto_indents`,
    /// adds each cursor's line holding only whitespace the edit put in.
    pub(crate) fn carry(
        &mut self,
        changes: &ChangeSet,
        base_epoch: u64,
        text: RopeSlice,
        epoch: u64,
        selection: &Selection,
        auto_indents: bool,
    ) {
        if self.epoch != base_epoch {
            self.spans.clear();
        }
        self.epoch = epoch;
        if self.spans.is_empty() && !auto_indents {
            return;
        }
        self.spans.retain(|span| !reaches_inside(changes, *span));
        for span in &mut self.spans {
            *span = map_span(changes, *span);
        }
        self.spans.retain(|&mut (start, end)| is_whole_line(text, start, end));
        if auto_indents {
            for end in cursors(selection, text) {
                let start = text.line_to_char(text.char_to_line(end));
                if is_blank_line(text, (start, end))
                    && inserted_all_of(changes.changes(), start..end)
                    && !self.spans.contains(&(start, end))
                {
                    self.spans.push((start, end));
                    self.session_mode = None;
                }
            }
        }
    }

    /// Takes the spans whose insert session ends as the editor settles in `mode` over `rope` at
    /// `epoch`: all of them, once `mode` is not the one first settled in after the newest went
    /// in. Returns their deletion.
    pub(crate) fn take_ended(
        &mut self,
        mode: ModeId,
        rope: &Rope,
        epoch: u64,
    ) -> Option<Transaction> {
        if self.epoch != epoch {
            self.spans.clear();
        }
        if self.spans.is_empty() || *self.session_mode.get_or_insert(mode) == mode {
            return None;
        }
        self.take_all(rope, epoch)
    }

    /// Takes every span, ending the insert session. Returns their deletion from `rope`, which is
    /// at `epoch`.
    pub(crate) fn take_all(&mut self, rope: &Rope, epoch: u64) -> Option<Transaction> {
        let spans = std::mem::take(&mut self.spans);
        if self.epoch == epoch { deletion(rope, spans) } else { None }
    }

    /// `txn`, measured at `base_epoch` against `rope`, with the deletion of each span it leaves
    /// alone on a line no cursor of `selection` is on: an edit elsewhere ends those spans' insert
    /// sessions. `None` when it ends none.
    pub(crate) fn trimming(
        &self,
        txn: &Transaction,
        base_epoch: u64,
        rope: &Rope,
        selection: &Selection,
    ) -> Option<Transaction> {
        if self.epoch != base_epoch || self.spans.is_empty() {
            return None;
        }
        let text = rope.slice(..);
        let lines: SmallVec<[usize; 1]> =
            cursors(selection, text).into_iter().map(|cursor| text.char_to_line(cursor)).collect();
        let mut edited = rope.clone();
        if !txn.apply(&mut edited) {
            return None;
        }
        let changes = txn.changes();
        let ended = self
            .spans
            .iter()
            .filter(|&&(start, _)| !lines.contains(&text.char_to_line(start)))
            .filter(|&&span| !reaches_inside(changes, span))
            .map(|&span| map_span(changes, span))
            .collect();
        let trim = deletion(&edited, ended)?;
        let selection = txn.selection().map(|selection| selection.clone().map(trim.changes()));
        let trimmed = Transaction::from(changes.clone().compose(trim.changes().clone()));
        Some(match selection {
            Some(selection) => trimmed.with_selection(selection),
            None => trimmed,
        })
    }
}

/// The deletion of each of `spans` still a blank line of `rope`; `None` when none is.
fn deletion(rope: &Rope, mut spans: SmallVec<[(usize, usize); 1]>) -> Option<Transaction> {
    let text = rope.slice(..);
    spans.retain(|span| is_blank_line(text, *span));
    spans.sort_unstable();
    spans.dedup();
    (!spans.is_empty()).then(|| Transaction::delete(rope, spans.into_iter()))
}

/// Whether a change other than a deletion inside `span` reaches inside it.
fn reaches_inside(changes: &ChangeSet, (start, end): (usize, usize)) -> bool {
    changes.changes_iter().any(|(from, to, inserted)| {
        let inserts = inserted.as_ref().is_some_and(|inserted| !inserted.is_empty());
        let deletes_inside = !inserts && start <= from && to <= end;
        let reaches =
            if from == to { start < from && from < end } else { from < end && to > start };
        reaches && !deletes_inside
    })
}

/// `span` through `changes`, shrinking with what they delete from it.
fn map_span(changes: &ChangeSet, (start, end): (usize, usize)) -> (usize, usize) {
    (changes.map_pos(start, Assoc::After), changes.map_pos(end, Assoc::Before))
}

/// Where each of `selection`'s cursors is, leaving out any range past the end of `text`.
fn cursors(selection: &Selection, text: RopeSlice) -> SmallVec<[usize; 1]> {
    selection
        .iter()
        .filter(|range| range.to() <= text.len_chars())
        .map(|range| range.cursor(text))
        .collect()
}

/// Whether `start..end` is a whole line of `text` short of its line ending, and not empty.
fn is_whole_line(text: RopeSlice, start: usize, end: usize) -> bool {
    let line = text.char_to_line(start);
    start < end && text.line_to_char(line) == start && line_end_char_index(&text, line) == end
}

/// Whether `span` is a whole, non-empty line of `text` holding only spaces and tabs.
fn is_blank_line(text: RopeSlice, (start, end): (usize, usize)) -> bool {
    is_whole_line(text, start, end)
        && text.slice(start..end).chars().all(|ch| ch == ' ' || ch == '\t')
}

/// Whether `changes` inserted every char of `span`, which is in the changed text.
fn inserted_all_of(changes: &[Operation], span: std::ops::Range<usize>) -> bool {
    let mut at = 0;
    let mut covered = span.start;
    for operation in changes {
        match operation {
            Operation::Retain(len) => at += len,
            Operation::Delete(_) => {}
            Operation::Insert(inserted) => {
                let end = at + inserted.chars().count();
                if at <= covered && covered < end {
                    covered = end;
                }
                at = end;
            }
        }
        if covered >= span.end {
            return true;
        }
        if at > covered {
            return false;
        }
    }
    false
}
