//! Built-in movement and selection operations on the editor widget.
//!
//! These are thin wrappers over the pure functions in [`crate::movement`]
//! that lock the buffer and apply the motion to every range in the
//! selection. Movement plugins bind these to keys via widget actions.

use ropey::RopeSlice;
use smallvec::SmallVec;

use crate::Tendril;
use crate::graphemes::next_grapheme_boundary;
use crate::line_ending;
use crate::movement;
use crate::movement::Direction;
use crate::movement::Movement;
use crate::runtime::GlobalRuntime;
use crate::selection::Range;
use crate::selection::Selection;
use crate::transaction::Change;
use crate::transaction::Transaction;
use crate::tui::widget::editor::Editor;

impl Editor {
    /// Apply a pure range transform to every range in the selection.
    fn transform_selection<F>(&mut self, mut f: F)
    where
        F: FnMut(RopeSlice<'_>, Range) -> Range,
    {
        let buffer_guard = self.document.buffer.read();
        let doc = buffer_guard.rope.slice(..);
        let selection = self.document.selection.clone().transform(|range| f(doc, range));
        drop(buffer_guard);
        self.document.selection = selection;
    }

    pub fn move_char_left(&mut self, count: u16, behaviour: Movement) {
        self.transform_selection(|doc, range| {
            movement::move_horizontally(doc, range, Direction::Backward, count as usize, behaviour)
        });
    }

    pub fn move_char_right(&mut self, count: u16, behaviour: Movement) {
        self.transform_selection(|doc, range| {
            movement::move_horizontally(doc, range, Direction::Forward, count as usize, behaviour)
        });
    }

    pub fn move_line_up(&mut self, count: u16, behaviour: Movement) {
        self.transform_selection(|doc, range| {
            movement::move_vertically(doc, range, Direction::Backward, count as usize, behaviour)
        });
    }

    pub fn move_line_down(&mut self, count: u16, behaviour: Movement) {
        self.transform_selection(|doc, range| {
            movement::move_vertically(doc, range, Direction::Forward, count as usize, behaviour)
        });
    }

    pub fn move_next_word_start(&mut self, count: u16) {
        self.transform_selection(|doc, range| {
            movement::move_next_word_start(doc, range, count as usize)
        });
    }

    pub fn move_prev_word_start(&mut self, count: u16) {
        self.transform_selection(|doc, range| {
            movement::move_prev_word_start(doc, range, count as usize)
        });
    }

    pub fn move_next_word_end(&mut self, count: u16) {
        self.transform_selection(|doc, range| {
            movement::move_next_word_end(doc, range, count as usize)
        });
    }

    pub fn move_next_long_word_start(&mut self, count: u16) {
        self.transform_selection(|doc, range| {
            movement::move_next_long_word_start(doc, range, count as usize)
        });
    }

    pub fn move_prev_long_word_start(&mut self, count: u16) {
        self.transform_selection(|doc, range| {
            movement::move_prev_long_word_start(doc, range, count as usize)
        });
    }

    pub fn move_next_long_word_end(&mut self, count: u16) {
        self.transform_selection(|doc, range| {
            movement::move_next_long_word_end(doc, range, count as usize)
        });
    }

    pub fn move_line_start(&mut self, behaviour: Movement) {
        self.transform_selection(|doc, range| movement::goto_line_start(doc, range, behaviour));
    }

    pub fn move_line_end(&mut self, behaviour: Movement) {
        self.transform_selection(|doc, range| movement::goto_line_end(doc, range, behaviour));
    }

    pub fn move_first_nonwhitespace(&mut self, behaviour: Movement) {
        self.transform_selection(|doc, range| {
            movement::goto_first_nonwhitespace(doc, range, behaviour)
        });
    }

    pub fn goto_file_start(&mut self, behaviour: Movement) {
        self.transform_selection(|doc, range| movement::goto_file_start(doc, range, behaviour));
    }

    pub fn goto_last_line(&mut self, behaviour: Movement) {
        self.transform_selection(|doc, range| movement::goto_last_line(doc, range, behaviour));
    }

    /// Number of lines in half of the most recently rendered viewport.
    fn half_page_lines(&self) -> u16 {
        self.document.state.last_area.map(|area| (area.height / 2).max(1)).unwrap_or(10)
    }

    pub fn move_half_page_up(&mut self, behaviour: Movement) {
        let lines = self.half_page_lines();
        self.move_line_up(lines, behaviour);
    }

    pub fn move_half_page_down(&mut self, behaviour: Movement) {
        let lines = self.half_page_lines();
        self.move_line_down(lines, behaviour);
    }

    /// Select the current line(s); repeating extends the selection one line
    /// further down.
    pub fn extend_line_below(&mut self) {
        self.transform_selection(movement::extend_line_below);
    }

    /// Collapse every range to a point at its block cursor.
    pub fn collapse_selection(&mut self) {
        self.transform_selection(movement::collapse_selection);
    }

    /// Delete the selected text. Empty (point) ranges delete the grapheme
    /// under the block cursor.
    pub fn delete_selection(&mut self, runtime: &GlobalRuntime) {
        let txn = {
            let buffer_guard = self.document.buffer.read();
            let slice = buffer_guard.rope.slice(..);
            Transaction::delete_by_selection(
                &buffer_guard.rope,
                &self.document.selection,
                |range| {
                    if range.is_empty() {
                        (range.from(), next_grapheme_boundary(slice, range.from()))
                    } else {
                        (range.from(), range.to())
                    }
                },
            )
        };
        self.apply_edit(&txn, runtime);
    }

    /// Insert a new blank line below each cursor's line and move the cursor
    /// onto it.
    pub fn open_line_below(&mut self, runtime: &GlobalRuntime) {
        self.open_line(runtime, OpenLine::Below);
    }

    /// Insert a new blank line above each cursor's line and move the cursor
    /// onto it.
    pub fn open_line_above(&mut self, runtime: &GlobalRuntime) {
        self.open_line(runtime, OpenLine::Above);
    }

    fn open_line(&mut self, runtime: &GlobalRuntime, position: OpenLine) {
        let txn = {
            let buffer_guard = self.document.buffer.read();
            let slice = buffer_guard.rope.slice(..);
            let line_ending_str = buffer_guard.line_ending.as_str();
            let line_ending_len = line_ending_str.chars().count();

            let mut changes: Vec<Change> = Vec::with_capacity(self.document.selection.len());
            let mut heads: SmallVec<[Range; 1]> = SmallVec::new();
            let mut offset = 0;
            for range in self.document.selection.iter() {
                let line = range.cursor_line(slice);
                let insert_at = match position {
                    OpenLine::Below => line_ending::line_end_char_index(&slice, line),
                    OpenLine::Above => slice.line_to_char(line),
                };

                // Two cursors on the same line need only one new line.
                if changes.last().is_some_and(|(from, _, _)| *from == insert_at) {
                    continue;
                }

                let head = match position {
                    // Below: the cursor lands at the start of the new line,
                    // just after the inserted line ending.
                    OpenLine::Below => insert_at + offset + line_ending_len,
                    // Above: the new blank line occupies the insert position.
                    OpenLine::Above => insert_at + offset,
                };

                changes.push((insert_at, insert_at, Some(Tendril::from(line_ending_str))));
                heads.push(Range::point(head));
                offset += line_ending_len;
            }

            let primary_index = self.document.selection.primary_index().min(heads.len() - 1);
            Transaction::change(&buffer_guard.rope, changes.into_iter())
                .with_selection(Selection::new(heads, primary_index))
        };
        self.apply_edit(&txn, runtime);
    }
}

#[derive(Copy, Clone)]
enum OpenLine {
    Below,
    Above,
}
