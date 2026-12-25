//! Adding, deleting and replacing the delimiters around each range of an editor's selection.

use std::collections::BTreeMap;

use keydo_core::Tendril;
use keydo_core::buffer::core::Buffer;
use keydo_core::movement::pair::FoundPair;
use keydo_core::movement::pair::Pair;
use keydo_core::movement::pair::PairSearch;
use keydo_core::runtime::GlobalRuntime;
use keydo_core::selection::Range;
use keydo_core::selection::Selection;
use keydo_core::transaction::Transaction;
use keydo_core::tui::widget::editor::Editor;
use keydo_core::tui::widget::editor::movement::PreparedEdit;
use smallvec::SmallVec;

/// Put `open` before every range and `close` after it, and select them with it.
pub fn add(editor: &mut Editor, open: &str, close: &str, runtime: &GlobalRuntime) -> bool {
    let added = open.chars().count() + close.chars().count();
    let edit = {
        let buffer = editor.document().buffer().read();
        let selection = editor.document().selection();
        let mut changes = Vec::with_capacity(selection.len() * 2);
        let mut ranges = SmallVec::with_capacity(selection.len());
        for (i, range) in selection.iter().enumerate() {
            changes.push((range.from(), range.from(), Some(Tendril::from(open))));
            changes.push((range.to(), range.to(), Some(Tendril::from(close))));
            let from = range.from() + i * added;
            let to = range.to() + (i + 1) * added;
            ranges.push(Range::new(from, to).with_direction(range.direction()));
        }
        let transaction = Transaction::change(buffer.rope(), changes.into_iter())
            .with_selection(Selection::new(ranges, selection.primary_index()));
        PreparedEdit::new(transaction, buffer.history().mutation_epoch())
    };
    editor.apply_prepared_edit(&edit, runtime)
}

/// How many ranges have a `count`th `pair` out, for [`delete`] and [`replace`] to change.
pub fn count_surrounded(editor: &Editor, pair: Pair, count: usize) -> usize {
    let buffer = editor.document().buffer().read();
    surrounding_pairs(&buffer, editor.document().selection(), pair, count).count()
}

/// Delete the delimiters of the `count`th `pair` out from every range that has one. `false` when
/// none does. A range that is itself the closest pair loses its own delimiters.
pub fn delete(editor: &mut Editor, pair: Pair, count: usize, runtime: &GlobalRuntime) -> bool {
    change_delimiters(editor, pair, count, None, runtime)
}

/// Replace the delimiters [`delete`] would delete with `open` and `close`.
pub fn replace(
    editor: &mut Editor,
    pair: Pair,
    count: usize,
    open: &str,
    close: &str,
    runtime: &GlobalRuntime,
) -> bool {
    change_delimiters(editor, pair, count, Some((open, close)), runtime)
}

fn change_delimiters(
    editor: &mut Editor,
    pair: Pair,
    count: usize,
    with: Option<(&str, &str)>,
    runtime: &GlobalRuntime,
) -> bool {
    let edit = {
        let buffer = editor.document().buffer().read();
        // In order, as the changes must be. Ranges in one pair share it, and a pair that uses a
        // delimiter of another is left out, as `"` does twice in `"a"b"`.
        let mut changes = BTreeMap::new();
        let selection = editor.document().selection();
        for FoundPair { open, close, .. } in surrounding_pairs(&buffer, selection, pair, count) {
            if !changes.contains_key(&open) && !changes.contains_key(&close) {
                changes.insert(open, with.map(|(open, _)| Tendril::from(open)));
                changes.insert(close, with.map(|(_, close)| Tendril::from(close)));
            }
        }
        let changes = changes.into_iter().map(|(pos, text)| (pos, pos + 1, text));
        let transaction = Transaction::change(buffer.rope(), changes);
        PreparedEdit::new(transaction, buffer.history().mutation_epoch())
    };
    editor.apply_prepared_edit(&edit, runtime)
}

/// The pair around each range that has one.
fn surrounding_pairs<'a>(
    buffer: &'a Buffer,
    selection: &'a Selection,
    pair: Pair,
    count: usize,
) -> impl Iterator<Item = FoundPair> + 'a {
    let mut search = PairSearch::new(buffer.rope().slice(..), buffer.syntax(), pair, count);
    selection.iter().filter_map(move |&range| search.around_or_selected(range))
}

#[cfg(test)]
mod tests;
