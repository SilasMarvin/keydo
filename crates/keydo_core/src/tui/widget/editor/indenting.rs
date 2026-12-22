//! Edits on the editor widget that indent as they go, computed by [`IndentContext`] from the
//! buffer's indentation and syntax tree.

use ropey::RopeSlice;

use crate::config::EditorConfig;
use crate::indent::IndentContext;
use crate::indent::LineEdge;
use crate::indent::Open;
use crate::line_ending::line_end_char_index;
use crate::movement::Direction;
use crate::movement::Movement;
use crate::object;
use crate::runtime::GlobalRuntime;
use crate::selection::Range;
use crate::selection::Selection;
use crate::transaction::Operation;
use crate::transaction::Transaction;
use crate::tui::widget::editor::Editor;

impl Editor {
    /// The transaction `edit` computes from this editor's buffer and selection.
    fn indent_edit(
        &self,
        config: &EditorConfig,
        runtime: &GlobalRuntime,
        edit: impl FnOnce(&IndentContext, &Selection) -> Option<Transaction>,
    ) -> Option<Transaction> {
        let buffer = self.document.buffer.read();
        let context = IndentContext::new(&buffer, runtime.languages(), config);
        edit(&context, self.document.selection())
    }

    /// Applies `txn`, or only moves to its selection when it changes no text.
    fn apply_or_select(&mut self, txn: Transaction, runtime: &GlobalRuntime) -> bool {
        if !txn.changes().is_empty() {
            return self.apply_change(txn, runtime);
        }
        if let Some(selection) = txn.selection() {
            self.set_selection(selection.clone());
        }
        false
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
        let txn = self.indent_edit(config, runtime, |context, selection| {
            Some(context.open_lines(selection, open, usize::from(count), true))
        });
        if let Some(txn) = txn {
            let _ = self.apply_change(txn, runtime);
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
        let txn = self.indent_edit(config, runtime, |context, selection| {
            Some(context.open_lines(selection, Open::Above, 1, false))
        });
        if let Some(txn) = txn {
            let _ = self.amend_last_edit(txn, runtime);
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
        let txn = self.indent_edit(config, runtime, |context, selection| {
            Some(context.insert_with_indent(selection, edge))
        });
        if let Some(txn) = txn
            && self.apply_or_select(txn, runtime)
        {
            self.indented_empty_lines = self.own_last_edit();
        }
    }

    /// One of the buffer's indentation levels at each cursor, `count` times, the first only
    /// reaching the next multiple of the level width.
    pub fn insert_tab(&mut self, count: u16, config: &EditorConfig, runtime: &GlobalRuntime) {
        let txn = self.indent_edit(config, runtime, |context, selection| {
            Some(context.insert_tab(selection, usize::from(count)))
        });
        if let Some(txn) = txn {
            let _ = self.apply_change(txn, runtime);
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
        let txn = self.indent_edit(config, runtime, |context, selection| {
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
        txn.is_some_and(|txn| !txn.changes().is_empty() && self.apply_change(txn, runtime))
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
        let txn = self.indent_edit(config, runtime, |context, selection| {
            context.join_lines(selection, usize::from(count), select_space)
        });
        txn.is_some_and(|txn| self.apply_change(txn, runtime))
    }

    /// Deletes the whitespace before each cursor at the end of its line when the line holds
    /// nothing else and this editor's last edit, still the newest, inserted all of it together
    /// with a line ending, or was [`Self::insert_with_indent`] and nothing since, without a new
    /// undo step. For leaving insert mode, so an untouched
    /// auto-indented line is left empty.
    pub fn clear_untouched_indent(&mut self, runtime: &GlobalRuntime) -> bool {
        let Some(changes) = self.own_last_edit() else { return false };
        let only_indented = self.indented_empty_lines.take().as_ref() == Some(&changes);
        let txn = {
            let buffer = self.document.buffer.read();
            let text = buffer.rope.slice(..);
            let mut spans: Vec<(usize, usize)> = self
                .document
                .selection()
                .iter()
                .filter_map(|range| {
                    let pos = range.cursor(text);
                    let line = range.cursor_line(text);
                    let line_start = text.line_to_char(line);
                    let untouched = line_start < pos
                        && pos == line_end_char_index(&text, line)
                        && text.slice(line_start..pos).chars().all(|ch| ch == ' ' || ch == '\t')
                        && (only_indented && inserted_all_of(changes.changes(), line_start..pos)
                            || inserted_with_a_line_ending(text, changes.changes(), line, pos));
                    untouched.then_some((line_start, pos))
                })
                .collect();
            spans.sort_unstable();
            spans.dedup();
            if spans.is_empty() {
                return false;
            }
            Transaction::delete(&buffer.rope, spans.into_iter())
        };
        self.amend_last_edit(txn, runtime)
    }
}

/// Whether `changes` inserted `line`'s leading whitespace up to `pos` along with the line ending
/// before it, as Enter and `o` do, or after it, as `O` does, rather than it being typed.
fn inserted_with_a_line_ending(
    text: RopeSlice,
    changes: &[Operation],
    line: usize,
    pos: usize,
) -> bool {
    let line_start = text.line_to_char(line);
    let before = line.checked_sub(1).map(|above| line_end_char_index(&text, above));
    let after = (line + 1 < text.len_lines()).then(|| text.line_to_char(line + 1));
    before.is_some_and(|before| inserted_all_of(changes, before..pos))
        || after.is_some_and(|after| inserted_all_of(changes, line_start..after))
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
