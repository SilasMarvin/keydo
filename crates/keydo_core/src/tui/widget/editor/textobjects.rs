//! Selecting text objects, and editing the delimiters around a selection.

use std::collections::BTreeMap;

use smallvec::SmallVec;

use crate::Tendril;
use crate::buffer::core::Buffer;
use crate::movement::pair::Pair;
use crate::movement::pair::PairSearch;
use crate::movement::textobject::Extent;
use crate::movement::textobject::TextObject;
use crate::movement::textobject::select_textobject;
use crate::runtime::GlobalRuntime;
use crate::selection::Range;
use crate::selection::Selection;
use crate::transaction::Transaction;
use crate::tui::widget::editor::Editor;
use crate::tui::widget::editor::movement::PreparedEdit;

impl Editor {
    /// Select the `object` at every cursor.
    ///
    /// `count` is how many paragraphs to select, or how many pairs out to go; words ignore it. A
    /// range with no such pair around it is unchanged. On whitespace there is no word, and only the
    /// cursor is left.
    pub fn select_textobject(&mut self, object: TextObject, extent: Extent, count: u16) {
        let selected = {
            let buffer = self.document.buffer.read();
            let selection = self.document.selection().clone();
            let text = buffer.rope.slice(..);
            select_textobject(text, buffer.syntax(), selection, object, extent, count as usize)
        };
        self.set_selection(selected);
    }

    /// Put `open` before every range and `close` after it, and select them with it.
    pub fn surround_add(&mut self, open: &str, close: &str, runtime: &GlobalRuntime) -> bool {
        let added = open.chars().count() + close.chars().count();
        let edit = {
            let buffer = self.document.buffer.read();
            let selection = self.document.selection();
            let mut changes = Vec::with_capacity(selection.len() * 2);
            let mut ranges = SmallVec::with_capacity(selection.len());
            for (i, range) in selection.iter().enumerate() {
                changes.push((range.from(), range.from(), Some(Tendril::from(open))));
                changes.push((range.to(), range.to(), Some(Tendril::from(close))));
                let from = range.from() + i * added;
                let to = range.to() + (i + 1) * added;
                ranges.push(Range::new(from, to).with_direction(range.direction()));
            }
            let txn = Transaction::change(&buffer.rope, changes.into_iter())
                .with_selection(Selection::new(ranges, selection.primary_index()));
            PreparedEdit::new(txn, buffer.history.mutation_epoch())
        };
        self.apply_prepared_edit(&edit, runtime)
    }

    /// How many ranges have a `count`th `pair` out, for [`Self::surround_delete`] and
    /// [`Self::surround_replace`] to change.
    pub fn surrounded_ranges(&self, pair: Pair, count: u16) -> usize {
        let buffer = self.document.buffer.read();
        let selection = self.document.selection();
        surrounding_pairs(&buffer, selection, pair, count).count()
    }

    /// Delete the delimiters of the `count`th `pair` out from every range that has one. `false`
    /// when none does. A range that is itself the closest pair loses its own delimiters.
    pub fn surround_delete(&mut self, pair: Pair, count: u16, runtime: &GlobalRuntime) -> bool {
        self.change_delimiters(pair, count, None, runtime)
    }

    /// Replace the delimiters [`Self::surround_delete`] would delete with `open` and `close`.
    pub fn surround_replace(
        &mut self,
        pair: Pair,
        count: u16,
        open: &str,
        close: &str,
        runtime: &GlobalRuntime,
    ) -> bool {
        self.change_delimiters(pair, count, Some((open, close)), runtime)
    }

    fn change_delimiters(
        &mut self,
        pair: Pair,
        count: u16,
        with: Option<(&str, &str)>,
        runtime: &GlobalRuntime,
    ) -> bool {
        let edit = {
            let buffer = self.document.buffer.read();
            // In order, as the changes must be. Ranges in one pair share it, and a pair that uses a
            // delimiter of another is left out, as `"` does twice in `"a"b"`.
            let mut changes = BTreeMap::new();
            for (open, close) in surrounding_pairs(&buffer, self.document.selection(), pair, count)
            {
                if !changes.contains_key(&open) && !changes.contains_key(&close) {
                    changes.insert(open, with.map(|(open, _)| Tendril::from(open)));
                    changes.insert(close, with.map(|(_, close)| Tendril::from(close)));
                }
            }
            let changes = changes.into_iter().map(|(pos, text)| (pos, pos + 1, text));
            PreparedEdit::new(
                Transaction::change(&buffer.rope, changes),
                buffer.history.mutation_epoch(),
            )
        };
        self.apply_prepared_edit(&edit, runtime)
    }
}

/// The char indices of the delimiters around each range that has them.
fn surrounding_pairs<'a>(
    buffer: &'a Buffer,
    selection: &'a Selection,
    pair: Pair,
    count: u16,
) -> impl Iterator<Item = (usize, usize)> + 'a {
    let text = buffer.rope.slice(..);
    let mut search = PairSearch::new(text, buffer.syntax(), pair, count as usize);
    selection.iter().filter_map(move |&range| search.around_or_selected(range))
}

#[cfg(test)]
mod tests;
