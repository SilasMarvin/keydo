//! Edits on the editor widget that indent as they go, computed by [`IndentContext`] from the
//! buffer's indentation and syntax tree.

use ropey::Rope;
use ropey::RopeSlice;
use smallvec::SmallVec;

use crate::config::EditorConfig;
use crate::indent::IndentContext;
use crate::indent::LineEdge;
use crate::indent::Open;
use crate::line_ending::line_end_char_index;
use crate::mode::ModeId;
use crate::movement::Direction;
use crate::movement::Movement;
use crate::object;
use crate::runtime::GlobalRuntime;
use crate::selection::Range;
use crate::selection::Selection;
use crate::transaction::Assoc;
use crate::transaction::ChangeSet;
use crate::transaction::Operation;
use crate::transaction::Transaction;
use crate::tui::widget::editor::Editor;
use crate::tui::widget::editor::movement::PreparedEdit;

impl Editor {
    /// The transaction `edit` computes from this editor's buffer and selection, and the epoch it
    /// is measured at.
    fn indent_edit(
        &self,
        config: &EditorConfig,
        runtime: &GlobalRuntime,
        edit: impl FnOnce(&IndentContext, &Selection) -> Option<Transaction>,
    ) -> Option<(Transaction, u64)> {
        let buffer = self.document.buffer.read();
        let context = IndentContext::new(&buffer, runtime.languages(), config);
        Some((edit(&context, self.document.selection())?, buffer.history.mutation_epoch()))
    }

    /// Applies `txn`, measured at `base_epoch`, as an undo step of its own, or only moves to its
    /// selection when it changes no text. `auto_indents` says it auto-indents the lines it leaves
    /// cursors on.
    fn apply_indent_edit(
        &mut self,
        (txn, base_epoch): (Transaction, u64),
        auto_indents: bool,
        runtime: &GlobalRuntime,
    ) -> bool {
        if txn.changes().is_empty() {
            if let Some(selection) = txn.selection() {
                self.set_selection(selection.clone());
            }
            return false;
        }
        let mut edit = PreparedEdit::new(txn, base_epoch);
        edit.auto_indents = auto_indents;
        self.apply_prepared_edit(&edit, runtime)
    }

    /// `count` new lines below each selected line, indented, or continuing its line comment,
    /// with a cursor on each.
    pub fn open_line_below(&mut self, count: u16, config: &EditorConfig, runtime: &GlobalRuntime) {
        self.open_lines(Open::Below, count, config, runtime);
    }

    /// `count` new lines above each selected line, indented, or continuing its line comment,
    /// with a cursor on each.
    pub fn open_line_above(&mut self, count: u16, config: &EditorConfig, runtime: &GlobalRuntime) {
        self.open_lines(Open::Above, count, config, runtime);
    }

    fn open_lines(
        &mut self,
        open: Open,
        count: u16,
        config: &EditorConfig,
        runtime: &GlobalRuntime,
    ) {
        let edit = self.indent_edit(config, runtime, |context, selection| {
            Some(context.open_lines(selection, open, usize::from(count), true))
        });
        if let Some(edit) = edit {
            let _ = self.apply_indent_edit(edit, true, runtime);
        }
    }

    /// Deletes the selection, and when every range is whole lines, opens an indented line above
    /// where they were, in the same undo step.
    pub fn change_selection(&mut self, config: &EditorConfig, runtime: &GlobalRuntime) {
        let linewise = {
            let buffer = self.document.buffer.read();
            self.document.selection().is_linewise(buffer.rope.slice(..))
        };
        self.delete_selection(runtime);
        if !linewise {
            return;
        }
        let edit = self.indent_edit(config, runtime, |context, selection| {
            Some(context.open_lines(selection, Open::Above, 1, false))
        });
        if let Some((txn, base_epoch)) = edit {
            let _ = self.amend_last_edit(&txn, base_epoch, true, runtime);
        }
    }

    /// A cursor per range at its line's `edge`, or, on an empty line, after the indentation
    /// computed for it.
    pub fn insert_with_indent(
        &mut self,
        edge: LineEdge,
        config: &EditorConfig,
        runtime: &GlobalRuntime,
    ) {
        let edit = self.indent_edit(config, runtime, |context, selection| {
            Some(context.insert_with_indent(selection, edge))
        });
        if let Some(edit) = edit {
            let _ = self.apply_indent_edit(edit, true, runtime);
        }
    }

    /// One of the buffer's indentation levels at each cursor, `count` times, the first only
    /// reaching the next multiple of the level width.
    pub fn insert_tab(&mut self, count: u16, config: &EditorConfig, runtime: &GlobalRuntime) {
        let edit = self.indent_edit(config, runtime, |context, selection| {
            Some(context.insert_tab(selection, usize::from(count)))
        });
        if let Some(edit) = edit {
            let _ = self.apply_indent_edit(edit, false, runtime);
        }
    }

    /// With a syntax tree and text before some cursor on its line, moves each cursor past the end
    /// of the syntax node it is in; otherwise [`Self::insert_tab`].
    pub fn smart_tab(&mut self, config: &EditorConfig, runtime: &GlobalRuntime) {
        let moved = {
            let buffer = self.document.buffer.read();
            let text = buffer.rope.slice(..);
            let selection = self.document.selection();
            let after_text = selection.iter().any(|range| {
                let cursor = range.cursor(text);
                let line_start = text.line_to_char(text.char_to_line(cursor));
                text.slice(line_start..cursor).chars().any(|ch| !ch.is_whitespace())
            });
            let syntax = buffer.language().and_then(|state| state.syntax.as_ref());
            syntax.filter(|_| after_text).map(|syntax| {
                // A cursor between two characters stands for the one after it.
                let blocks = selection
                    .clone()
                    .transform(|range| Range::point(range.cursor(text)).min_width_1(text));
                object::move_to_node_boundary(
                    syntax,
                    text,
                    blocks,
                    Direction::Forward,
                    Movement::Move,
                )
                .transform(|range| Range::point(range.from()))
            })
        };
        match moved {
            Some(selection) => self.set_selection(selection),
            None => self.insert_tab(1, config, runtime),
        }
    }

    /// Gives every non-blank line the selection touches the indentation its language's indent
    /// query computes. `false` when no line changes, or the language has no indent query.
    pub fn reindent_selection(&mut self, config: &EditorConfig, runtime: &GlobalRuntime) -> bool {
        let edit = self.indent_edit(config, runtime, |context, selection| {
            let mut lines: Vec<usize> = Vec::new();
            for range in selection.iter() {
                let (start, end) = range.line_range(context.text());
                lines.extend(start..=end);
            }
            lines.sort_unstable();
            lines.dedup();
            let changes = lines.into_iter().flat_map(|line| context.reindent(line..line + 1));
            Some(Transaction::change(context.rope(), changes))
        });
        edit.is_some_and(|edit| self.apply_indent_edit(edit, false, runtime))
    }

    /// Joins each range's lines, or a range on one line with the `count` lines below it,
    /// dropping each joined line's leading whitespace and repeated comment token. With
    /// `select_space`, selects each separating space.
    pub fn join_selections(
        &mut self,
        count: u16,
        select_space: bool,
        config: &EditorConfig,
        runtime: &GlobalRuntime,
    ) -> bool {
        let edit = self.indent_edit(config, runtime, |context, selection| {
            context.join_lines(selection, usize::from(count), select_space)
        });
        edit.is_some_and(|edit| self.apply_indent_edit(edit, false, runtime))
    }

    /// Takes the auto-indentation whose insert session has ended now the editor settles in
    /// `mode`, one other than the mode it first settled in after the newest span went in. Returns
    /// its deletion and the epoch it is measured at, for [`Self::amend_last_edit`].
    pub(crate) fn take_ended_auto_indent(&mut self, mode: ModeId) -> Option<(Transaction, u64)> {
        let buffer = self.document.buffer.read();
        let epoch = buffer.history.mutation_epoch();
        let record = &mut self.auto_indent;
        if record.epoch != epoch {
            record.spans.clear();
        }
        if record.spans.is_empty() || *record.session_mode.get_or_insert(mode) == mode {
            return None;
        }
        let text = buffer.rope.slice(..);
        let mut ended = std::mem::take(&mut record.spans);
        ended.retain(|&mut (start, end)| {
            is_whole_line(text, start, end) && is_blank(text.slice(start..end))
        });
        ended.sort_unstable();
        ended.dedup();
        (!ended.is_empty()).then(|| (Transaction::delete(&buffer.rope, ended.into_iter()), epoch))
    }
}

/// The leading whitespace auto-indent put in at an editor's cursors, on lines only dedenting has
/// touched since: what ending the insert session clears.
#[derive(Debug, Default)]
pub(crate) struct AutoIndent {
    /// The buffer epoch the spans are measured at; the record is void at any other.
    epoch: u64,
    /// Each a line's whole text, `line_start..line_end`, all spaces and tabs.
    spans: SmallVec<[(usize, usize); 1]>,
    /// The mode the editor first settled in after the newest span went in; settling in another
    /// ends the session.
    session_mode: Option<ModeId>,
}

impl AutoIndent {
    /// Carries the record through this editor's edit of `changes`, measured at `base_epoch`,
    /// which left `text` at `epoch` and `selection` on it. A record measured at another epoch is
    /// dropped first. A span shrinks with deletions inside it, and is dropped when any
    /// other change reaches inside it or when it no longer spans its whole line. With
    /// `auto_indents`, adds each cursor's line holding only whitespace the edit put in.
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
                if is_whole_line(text, start, end)
                    && is_blank(text.slice(start..end))
                    && inserted_all_of(changes.changes(), start..end)
                    && !self.spans.contains(&(start, end))
                {
                    self.spans.push((start, end));
                    self.session_mode = None;
                }
            }
        }
    }
}

impl AutoIndent {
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
        let edited_text = edited.slice(..);
        let mut ended: SmallVec<[(usize, usize); 1]> = self
            .spans
            .iter()
            .filter(|&&(start, _)| !lines.contains(&text.char_to_line(start)))
            .filter(|&&span| !reaches_inside(changes, span))
            .map(|&span| map_span(changes, span))
            .filter(|&(start, end)| {
                is_whole_line(edited_text, start, end) && is_blank(edited_text.slice(start..end))
            })
            .collect();
        if ended.is_empty() {
            return None;
        }
        ended.sort_unstable();
        ended.dedup();
        let trim = Transaction::delete(&edited, ended.into_iter());
        let selection = txn.selection().map(|selection| selection.clone().map(trim.changes()));
        let trimmed = Transaction::from(changes.clone().compose(trim.changes().clone()));
        Some(match selection {
            Some(selection) => trimmed.with_selection(selection),
            None => trimmed,
        })
    }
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

fn is_blank(text: RopeSlice) -> bool {
    text.chars().all(|ch| ch == ' ' || ch == '\t')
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

#[cfg(test)]
mod tests;
