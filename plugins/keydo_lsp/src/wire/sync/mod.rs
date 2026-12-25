//! Telling a server what changed, rather than what the file now says.
//!
//! The protocol's two edit shapes are not the same shape. `TextEdit`s all describe the
//! *original* document and are applied together. The changes in a `didChange` are applied one
//! after another, so each one's positions are in the document as the ones before it left it. A
//! change's start is therefore read off the new text and its end by walking the old text from
//! there.

use gen_lsp_types::Position;
use gen_lsp_types::Range;
use gen_lsp_types::TextDocumentContentChangePartial;
use keydo_core::transaction::ChangeSet;
use keydo_core::transaction::Operation;
use ropey::Rope;
use ropey::RopeSlice;

use crate::wire::position;

/// The changes `changeset` made, as `TextDocumentContentChangeEvent`s.
///
/// `old` is the text the server currently holds and `new` is `changeset` applied to it. Both
/// are needed: the positions are in the new document and the lengths are in the old one.
///
/// `None` when an edit cuts a `\r\n` in half. LSP has no way to name a position between those
/// two characters — they are one line break — so there is no range that says what happened,
/// and the caller sends the whole document instead. Also `None` when the changes would take
/// more to send than a document that is not small, as a reformat's change per line can.
pub fn incremental(
    old: &Rope,
    new: &Rope,
    changeset: &ChangeSet,
) -> Option<Vec<TextDocumentContentChangePartial>> {
    let old_text = old.slice(..);
    let new_text = new.slice(..);
    let mut operations = changeset.changes().iter().peekable();
    let mut old_pos = 0;
    let mut new_pos = 0;
    let mut changes = Vec::new();
    let (mut payload, mut counted) = (0, 0);

    while let Some(operation) = operations.next() {
        let len = match operation {
            Operation::Delete(n) | Operation::Retain(n) => *n,
            Operation::Insert(_) => 0,
        };
        let mut old_end = old_pos + len;

        match operation {
            // Text neither side touched. Nothing to say about it; both cursors move on.
            Operation::Retain(n) => new_pos += n,
            Operation::Delete(_) => {
                if splits_a_line_break(old_text, old_pos, old_end) {
                    return None;
                }
                let start = position::char_to_position(new_text, new_pos);
                let end = position::traverse(start, old_text.slice(old_pos..old_end));
                changes.push(event(start, end, ""));
            }
            Operation::Insert(inserted) => {
                let start = position::char_to_position(new_text, new_pos);
                new_pos += inserted.chars().count();
                // A delete straight after an insert is one replacement, not two changes. Sent
                // as two, the insert would land before the text it was meant to replace.
                let end = match operations.peek() {
                    Some(Operation::Delete(n)) => {
                        old_end = old_pos + n;
                        if splits_a_line_break(old_text, old_pos, old_end) {
                            return None;
                        }
                        let end = position::traverse(start, old_text.slice(old_pos..old_end));
                        operations.next();
                        end
                    }
                    _ => start,
                };
                changes.push(event(start, end, inserted));
            }
        }
        old_pos = old_end;
        if let Some(change) = changes.get(counted) {
            counted += 1;
            payload += CHANGE_OVERHEAD + change.text.len();
        }
        if payload > new.len_bytes().max(SMALL_DOCUMENT) {
            return None;
        }
    }

    Some(changes)
}

/// Roughly the bytes a change's range and field names take in the JSON.
const CHANGE_OVERHEAD: usize = 80;

/// Below this many bytes the whole document is cheap either way, so changes are always sent.
const SMALL_DOCUMENT: usize = 4096;

/// Whether `old[from..to]` cuts a `\r\n` in half at either end.
///
/// Those two characters are one line break, so a boundary between them is not a position LSP
/// can name: the range would either reach a line that does not exist or land a character wide
/// of where it meant.
fn splits_a_line_break(old: RopeSlice, from: usize, to: usize) -> bool {
    let between = |at: usize| {
        at > 0 && at < old.len_chars() && old.char(at - 1) == '\r' && old.char(at) == '\n'
    };
    between(from) || between(to)
}

fn event(start: Position, end: Position, text: &str) -> TextDocumentContentChangePartial {
    TextDocumentContentChangePartial {
        range: Range { start, end },
        text: text.to_string(),
        ..Default::default()
    }
}

#[cfg(test)]
mod tests;
