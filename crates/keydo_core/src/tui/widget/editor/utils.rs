use ropey::RopeSlice;

use crate::line_ending;
use crate::selection::Range;
use crate::selection::Selection;
use crate::transaction::Transaction;

pub fn apply_transaction(doc: &mut ropey::Rope, selection: &mut Selection, txn: Transaction) {
    let _ = txn.apply(doc);
    if let Some(new_selection) = txn.selection() {
        *selection = new_selection.clone();
    } else {
        *selection = selection.clone().map(txn.changes());
    }
}

pub fn move_vert(
    doc: RopeSlice<'_>,
    selection: Selection,
    delta: isize,
    extend: bool,
) -> Selection {
    if delta == 0 {
        return selection;
    }

    selection.transform(|range| move_range_vert(doc, range, delta, extend))
}

fn move_range_vert(doc: RopeSlice<'_>, range: Range, delta: isize, extend: bool) -> Range {
    let cursor = range.cursor(doc);
    let line = doc.char_to_line(cursor);
    let last_line = doc.len_lines().saturating_sub(1);

    let magnitude = if delta == isize::MIN { usize::MAX } else { delta.unsigned_abs() as usize };

    let target_line = if delta < 0 {
        line.saturating_sub(magnitude)
    } else {
        line.saturating_add(magnitude).min(last_line)
    };

    let col = cursor - doc.line_to_char(line);
    let target_start = doc.line_to_char(target_line);
    let target_end = line_ending::line_end_char_index(&doc, target_line);
    let target_len = target_end.saturating_sub(target_start);
    let target_cursor = target_start + col.min(target_len);

    range.put_cursor(doc, target_cursor, extend)
}
