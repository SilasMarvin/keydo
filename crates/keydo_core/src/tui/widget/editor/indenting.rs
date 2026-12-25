//! Edits on the editor widget that indent as they go, computed by [`IndentContext`] from the
//! buffer's indentation and syntax tree.

use crate::comment::CommentStyle;
use crate::comment::NoCommentTokens;
use crate::config::EditorConfig;
use crate::indent::IndentContext;
use crate::indent::LineEdge;
use crate::indent::Open;
use crate::movement::Direction;
use crate::movement::Movement;
use crate::object;
use crate::runtime::GlobalRuntime;
use crate::selection::Range;
use crate::selection::Selection;
use crate::transaction::Transaction;
use crate::tui::widget::editor::Editor;
use crate::tui::widget::editor::auto_indent::BlankLines;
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
        if auto_indents {
            edit.blank_lines = BlankLines::Indent;
        }
        self.apply_prepared_edit(&edit, runtime)
    }

    /// Comments the selection in the language it is in, or uncomments it when all of it is a
    /// comment. `false` when nothing changed, such as on a blank line.
    pub fn toggle_comments(
        &mut self,
        style: CommentStyle,
        config: &EditorConfig,
        runtime: &GlobalRuntime,
    ) -> Result<bool, NoCommentTokens> {
        let again = move |editor: &mut Self, config: &EditorConfig, runtime: &GlobalRuntime| {
            let _ = editor.toggle_comments(style, config, runtime);
        };
        self.as_step(again, |editor| {
            let edit = {
                let buffer = editor.document.buffer.read();
                let context = IndentContext::new(&buffer, runtime.languages(), config);
                let txn = context.toggle_comments(editor.document.selection(), style)?;
                (txn, buffer.history.mutation_epoch())
            };
            Ok(editor.apply_indent_edit(edit, false, runtime))
        })
    }

    /// `count` new lines below each selected line, indented, or continuing its line comment,
    /// with a cursor on each.
    pub fn open_line_below(&mut self, count: u16, config: &EditorConfig, runtime: &GlobalRuntime) {
        let again = move |editor: &mut Self, config: &EditorConfig, runtime: &GlobalRuntime| {
            editor.open_line_below(count, config, runtime);
        };
        self.as_step(again, |editor| {
            editor.open_lines(Open::Below, count, config, runtime);
        })
    }

    /// `count` new lines above each selected line, indented, or continuing its line comment,
    /// with a cursor on each.
    pub fn open_line_above(&mut self, count: u16, config: &EditorConfig, runtime: &GlobalRuntime) {
        let again = move |editor: &mut Self, config: &EditorConfig, runtime: &GlobalRuntime| {
            editor.open_line_above(count, config, runtime);
        };
        self.as_step(again, |editor| {
            editor.open_lines(Open::Above, count, config, runtime);
        })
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
        let again = move |editor: &mut Self, config: &EditorConfig, runtime: &GlobalRuntime| {
            editor.change_selection(config, runtime);
        };
        self.as_step(again, |editor| {
            let linewise = {
                let buffer = editor.document.buffer.read();
                editor.document.selection().is_linewise(buffer.rope.slice(..))
            };
            editor.delete_selection(runtime);
            if !linewise {
                return;
            }
            let edit = editor.indent_edit(config, runtime, |context, selection| {
                Some(context.open_lines(selection, Open::Above, 1, false))
            });
            if let Some((txn, base_epoch)) = edit {
                let _ = editor.amend_last_edit(&txn, base_epoch, true, runtime);
            }
        })
    }

    /// A cursor per range at its line's `edge`, or, on an empty line, after the indentation
    /// computed for it.
    pub fn insert_with_indent(
        &mut self,
        edge: LineEdge,
        config: &EditorConfig,
        runtime: &GlobalRuntime,
    ) {
        let again = move |editor: &mut Self, config: &EditorConfig, runtime: &GlobalRuntime| {
            editor.insert_with_indent(edge, config, runtime);
        };
        self.as_step(again, |editor| {
            let edit = editor.indent_edit(config, runtime, |context, selection| {
                Some(context.insert_with_indent(selection, edge))
            });
            if let Some(edit) = edit {
                let _ = editor.apply_indent_edit(edit, true, runtime);
            }
        })
    }

    /// One of the buffer's indentation levels at each cursor, `count` times, the first only
    /// reaching the next multiple of the level width.
    pub fn insert_tab(&mut self, count: u16, config: &EditorConfig, runtime: &GlobalRuntime) {
        let again = move |editor: &mut Self, config: &EditorConfig, runtime: &GlobalRuntime| {
            editor.insert_tab(count, config, runtime);
        };
        self.as_step(again, |editor| {
            let edit = editor.indent_edit(config, runtime, |context, selection| {
                Some(context.insert_tab(selection, usize::from(count)))
            });
            if let Some(edit) = edit {
                let _ = editor.apply_indent_edit(edit, false, runtime);
            }
        })
    }

    /// With a syntax tree and text before some cursor on its line, moves each cursor past the end
    /// of the syntax node it is in; otherwise [`Self::insert_tab`].
    pub fn smart_tab(&mut self, config: &EditorConfig, runtime: &GlobalRuntime) {
        let again = move |editor: &mut Self, config: &EditorConfig, runtime: &GlobalRuntime| {
            editor.smart_tab(config, runtime);
        };
        self.as_step(again, |editor| {
            let moved = {
                let buffer = editor.document.buffer.read();
                let text = buffer.rope.slice(..);
                let selection = editor.document.selection();
                let after_text = selection.iter().any(|range| {
                    let cursor = range.cursor(text);
                    let line_start = text.line_to_char(text.char_to_line(cursor));
                    text.slice(line_start..cursor).chars().any(|ch| !ch.is_whitespace())
                });
                let syntax = buffer.syntax();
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
                Some(selection) => editor.set_selection(selection),
                None => editor.insert_tab(1, config, runtime),
            }
        })
    }

    /// Gives every non-blank line the selection touches the indentation its language's indent
    /// query computes. `false` when no line changes, or the language has no indent query.
    pub fn reindent_selection(&mut self, config: &EditorConfig, runtime: &GlobalRuntime) -> bool {
        let again = move |editor: &mut Self, config: &EditorConfig, runtime: &GlobalRuntime| {
            editor.reindent_selection(config, runtime);
        };
        self.as_step(again, |editor| {
            let edit = editor.indent_edit(config, runtime, |context, selection| {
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
            edit.is_some_and(|edit| editor.apply_indent_edit(edit, false, runtime))
        })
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
        let again = move |editor: &mut Self, config: &EditorConfig, runtime: &GlobalRuntime| {
            editor.join_selections(count, select_space, config, runtime);
        };
        self.as_step(again, |editor| {
            let edit = editor.indent_edit(config, runtime, |context, selection| {
                context.join_lines(selection, usize::from(count), select_space)
            });
            edit.is_some_and(|edit| editor.apply_indent_edit(edit, false, runtime))
        })
    }
}

#[cfg(test)]
mod tests;
