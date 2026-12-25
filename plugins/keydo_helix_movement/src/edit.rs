//! Edits of the text each range of an editor's selection covers, or of the lines beside it.

use keydo_core::Tendril;
use keydo_core::graphemes::nth_next_grapheme_boundary;
use keydo_core::line_ending::line_end_char_index;
use keydo_core::movement::increment;
use keydo_core::runtime::GlobalRuntime;
use keydo_core::selection::Range;
use keydo_core::selection::Selection;
use keydo_core::transaction::Change;
use keydo_core::transaction::Transaction;
use keydo_core::tui::widget::editor::Editor;
use keydo_core::tui::widget::editor::movement::PreparedEdit;
use ropey::RopeSlice;
use smallvec::SmallVec;

use crate::edit::case::CaseTransform;

pub mod case;

/// Replace characters with copies of `ch`: `count` of them from the start of each range, or without
/// a count above 1, all that the range covers.
pub fn replace_with_char(editor: &mut Editor, ch: char, count: usize, runtime: &GlobalRuntime) {
    let copies = |count| Some(Tendril::from(ch.to_string().repeat(count)));
    change_ranges(editor, runtime, |text, range| {
        if count > 1 {
            let end = nth_next_grapheme_boundary(text, range.from(), count);
            (range.from(), end, copies(count))
        } else {
            (range.from(), range.to(), copies(range.len()))
        }
    });
}

/// Change the case of the text in every range.
pub fn change_case(editor: &mut Editor, kind: CaseTransform, runtime: &GlobalRuntime) {
    change_ranges(editor, runtime, |text, range| {
        (range.from(), range.to(), Some(case::transform(range.slice(text), kind)))
    });
}

/// Insert a blank line below each cursor's line without moving the cursor.
pub fn insert_newline_below(editor: &mut Editor, runtime: &GlobalRuntime) {
    let line_ending = Tendril::from(editor.document().buffer().read().line_ending().as_str());
    change_ranges(editor, runtime, |text, range| {
        let at = line_end_char_index(&text, range.cursor_line(text));
        (at, at, Some(line_ending.clone()))
    });
}

/// Insert a blank line above each cursor's line without moving the cursor.
pub fn insert_newline_above(editor: &mut Editor, runtime: &GlobalRuntime) {
    let line_ending = Tendril::from(editor.document().buffer().read().line_ending().as_str());
    change_ranges(editor, runtime, |text, range| {
        let at = text.line_to_char(range.cursor_line(text));
        (at, at, Some(line_ending.clone()))
    });
}

/// Makes one change for every range.
fn change_ranges(
    editor: &mut Editor,
    runtime: &GlobalRuntime,
    change: impl Fn(RopeSlice<'_>, Range) -> Change,
) {
    let edit = {
        let buffer = editor.document().buffer().read();
        let (rope, selection) = (buffer.rope(), editor.document().selection());
        let change = |range: &Range| change(rope.slice(..), *range);
        let transaction = Transaction::change_by_selection(rope, selection, change);
        PreparedEdit::new(transaction, buffer.history().mutation_epoch())
    };
    editor.apply_prepared_edit(&edit, runtime);
}

/// Add `amount`, which can be negative, to the integer each range covers, and select what is
/// written. A range over anything else is unchanged. `false` when no range covers an integer.
pub fn increment_number(editor: &mut Editor, amount: i64, runtime: &GlobalRuntime) -> bool {
    let edit = {
        let buffer = editor.document().buffer().read();
        let selection = editor.document().selection();
        let mut changes: Vec<Change> = Vec::with_capacity(selection.len());
        let mut ranges: SmallVec<[Range; 1]> = SmallVec::with_capacity(selection.len());
        // How much longer the text before a range has become.
        let mut grown: isize = 0;
        for range in selection {
            let from = (range.from() as isize + grown) as usize;
            let fragment = range.fragment(buffer.rope().slice(..));
            let Some(number) = increment::integer(&fragment, amount) else {
                ranges.push(Range::new(from, from + range.len()));
                continue;
            };
            let len = number.chars().count();
            grown += len as isize - range.len() as isize;
            ranges.push(Range::new(from, from + len));
            changes.push((range.from(), range.to(), Some(number)));
        }
        if changes.is_empty() {
            return false;
        }
        let transaction = Transaction::change(buffer.rope(), changes.into_iter())
            .with_selection(Selection::new(ranges, selection.primary_index()));
        PreparedEdit::new(transaction, buffer.history().mutation_epoch())
    };
    editor.apply_prepared_edit(&edit, runtime)
}

#[cfg(test)]
mod tests;
