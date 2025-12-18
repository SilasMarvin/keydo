use ropey::RopeSlice;

use crate::line_ending;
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

pub fn move_vert(doc: RopeSlice<'_>, cursor: usize, delta: isize) -> Selection {
    if delta == 0 {
        return Selection::point(cursor);
    }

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
    Selection::point(target_start + col.min(target_len))
}
