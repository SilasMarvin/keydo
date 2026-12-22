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
mod tests {
    use keydo_core::transaction::Transaction;

    use super::*;

    /// Applies `edits` to `before` and describes them the way the wire does.
    ///
    /// Each edit is `(from_char, to_char, text)`, which is what a transaction is built from.
    fn changes(
        before: &str,
        edits: &[(usize, usize, &str)],
    ) -> (Rope, Vec<TextDocumentContentChangePartial>) {
        let old = Rope::from_str(before);
        let transaction = Transaction::change(
            &old,
            edits.iter().map(|(from, to, text)| (*from, *to, Some((*text).into()))),
        );
        let mut new = old.clone();
        assert!(transaction.apply(&mut new), "the edits apply");
        let described = incremental(&old, &new, transaction.changes()).expect("describable");
        (new, described)
    }

    fn range(change: &TextDocumentContentChangePartial) -> ((u32, u32), (u32, u32)) {
        let Range { start, end } = change.range;
        ((start.line, start.character), (end.line, end.character))
    }

    /// Applying what we said we did, to what the server had, must give what we now have. This
    /// is the whole contract: anything else silently desynchronises the server from the buffer.
    fn agrees(
        before: &str,
        edits: &[(usize, usize, &str)],
    ) -> Vec<TextDocumentContentChangePartial> {
        let (new, described) = changes(before, edits);
        let mut server = Rope::from_str(before);
        for change in &described {
            let start = position::position_to_char(server.slice(..), change.range.start)
                .expect("a start the server can find");
            let end = position::position_to_char(server.slice(..), change.range.end)
                .expect("an end the server can find");
            server.remove(start..end);
            server.insert(start, &change.text);
        }
        assert_eq!(server.to_string(), new.to_string(), "the server ends up where the buffer is");
        described
    }

    #[test]
    fn typing_a_character_sends_that_character() {
        let described = agrees("fn main() {}\n", &[(3, 3, "x")]);

        assert_eq!(described.len(), 1);
        assert_eq!(range(&described[0]), ((0, 3), (0, 3)), "an insert is an empty range");
        assert_eq!(described[0].text, "x");
    }

    #[test]
    fn deleting_sends_the_range_and_nothing_to_put_in_it() {
        let described = agrees("fn main() {}\n", &[(3, 7, "")]);

        assert_eq!(described.len(), 1);
        assert_eq!(range(&described[0]), ((0, 3), (0, 7)));
        assert_eq!(described[0].text, "");
    }

    /// An insert and a delete at one place is one replacement. Sent as two changes the insert
    /// would land before the text it was meant to replace.
    #[test]
    fn replacing_is_one_change_and_not_two() {
        let described = agrees("fn main() {}\n", &[(3, 7, "run")]);

        assert_eq!(described.len(), 1, "one replacement");
        assert_eq!(range(&described[0]), ((0, 3), (0, 7)));
        assert_eq!(described[0].text, "run");
    }

    /// The reason this is not just a list of `TextEdit`s: each change is applied to the
    /// document the one before it left, so the second range is not in the original coordinates.
    #[test]
    fn later_changes_are_positioned_after_the_earlier_ones_landed() {
        let described = agrees("aaa\nbbb\nccc\n", &[(0, 1, "xyz"), (4, 5, "")]);

        assert_eq!(described.len(), 2);
        assert_eq!(range(&described[0]), ((0, 0), (0, 1)));
        assert_eq!(range(&described[1]), ((1, 0), (1, 1)), "line 2, in the document as it now is");
    }

    #[test]
    fn an_edit_spanning_lines_reaches_across_them() {
        let described = agrees("one\ntwo\nthree\n", &[(2, 9, "X")]);

        assert_eq!(described.len(), 1);
        assert_eq!(range(&described[0]), ((0, 2), (2, 1)), "from line 1 into line 3");
    }

    #[test]
    fn inserting_a_newline_splits_the_line() {
        let described = agrees("ab\n", &[(1, 1, "\n")]);

        assert_eq!(described.len(), 1);
        assert_eq!(range(&described[0]), ((0, 1), (0, 1)));
        assert_eq!(described[0].text, "\n");
    }

    /// Columns are UTF-16 code units, so an emoji before the edit is two, not one and not four.
    #[test]
    fn a_column_past_an_emoji_is_counted_in_utf16() {
        let described = agrees("// 🦀 here\n", &[(8, 8, "!")]);

        assert_eq!(range(&described[0]).0, (0, 9), "three ascii, a two-unit crab, a space, four");
    }

    /// Deleting text containing an emoji: the end is found by walking the *old* text, so the
    /// width it removed has to be measured there.
    #[test]
    fn a_deletion_over_an_emoji_measures_the_old_text() {
        let described = agrees("x🦀y\n", &[(1, 2, "")]);

        assert_eq!(range(&described[0]), ((0, 1), (0, 3)), "the crab was two units wide");
    }

    /// LSP counts `\r\n` as one line ending. Counting it as two would put every subsequent
    /// change a line out.
    #[test]
    fn a_crlf_file_counts_its_line_endings_once() {
        let described = agrees("one\r\ntwo\r\n", &[(8, 8, "!")]);

        assert_eq!(range(&described[0]).0, (1, 3), "line 2, after `two`");
    }

    /// Undo is a transaction like any other, and describing it wrongly desynchronises the
    /// server exactly as badly as describing an edit wrongly.
    #[test]
    fn putting_a_deleted_word_back_is_describable() {
        let described = agrees("fn run() {}\n", &[(3, 6, "main")]);

        assert_eq!(described.len(), 1);
        assert_eq!(described[0].text, "main");
    }

    /// Two edits made before either was described: each is described against the text the one
    /// before it left, not against the buffer, which by then holds both.
    ///
    /// Reading the buffer here would describe the first edit in coordinates that already
    /// include the second, and a server taking edits would be wrong from then on.
    #[test]
    fn edits_described_one_after_the_other_each_start_where_the_last_ended() {
        let start = Rope::from_str("aaa\nbbb\nccc\n");
        let first = Transaction::change(&start, [(0, 1, Some("xyz".into()))].into_iter());
        let mut between = start.clone();
        assert!(first.apply(&mut between), "the first edit applies to the start");
        let second = Transaction::change(&between, [(6, 7, None)].into_iter());
        let mut end = between.clone();
        assert!(second.apply(&mut end), "the second applies to what the first left");

        // Both describe themselves before either is sent, which is the order the plugin sees.
        let described = [
            incremental(&start, &between, first.changes()).expect("describable"),
            incremental(&between, &end, second.changes()).expect("describable"),
        ];

        let mut server = start.clone();
        for change in described.iter().flatten() {
            let at = |place: Position| {
                position::position_to_char(server.slice(..), place)
                    .expect("a position the server can find")
            };
            let (from, to) = (at(change.range.start), at(change.range.end));
            server.remove(from..to);
            server.insert(from, &change.text);
        }

        assert_eq!(server.to_string(), end.to_string(), "the server ends up where the buffer is");
    }

    /// A transaction that changed nothing says nothing, rather than saying the whole document
    /// is unchanged in some roundabout way.
    #[test]
    fn a_transaction_that_touched_nothing_sends_nothing() {
        let (_, described) = changes("fn main() {}\n", &[]);

        assert!(described.is_empty());
    }

    #[test]
    fn a_change_on_every_line_of_a_large_document_sends_the_document() {
        let before = "x = 1\n".repeat(2_000);
        let old = Rope::from_str(&before);
        let edits = (0..2_000).map(|line| (line * 6, line * 6, Some("    ".into())));
        let transaction = Transaction::change(&old, edits);
        let mut new = old.clone();
        assert!(transaction.apply(&mut new));

        assert!(incremental(&old, &new, transaction.changes()).is_none());
        let one_line = Transaction::change(&old, [(0, 0, Some("    ".into()))].into_iter());
        let mut new = old.clone();
        assert!(one_line.apply(&mut new));
        assert!(incremental(&old, &new, one_line.changes()).is_some(), "one change is cheaper");

        // 100 changes of about 84 bytes weigh less than the 12 KB of text, counted once each.
        let sparse = (0..100).map(|line| (line * 120, line * 120, Some("    ".into())));
        let sparse = Transaction::change(&old, sparse);
        let mut new = old.clone();
        assert!(sparse.apply(&mut new));
        assert!(
            incremental(&old, &new, sparse.changes()).is_some(),
            "a sparse reindent is cheaper"
        );
    }

    /// `\r\n` is one line break, so there is no LSP position between the two characters. An
    /// edit that cuts one in half cannot be described, and saying so is what makes the caller
    /// send the whole document instead of a range that means something else.
    #[test]
    fn an_edit_that_cuts_a_crlf_in_half_is_not_describable() {
        let old = Rope::from_str("a\r\nb");
        let transaction = Transaction::change(&old, [(2, 3, None)].into_iter());
        let mut new = old.clone();
        assert!(transaction.apply(&mut new), "the edit applies");

        assert!(incremental(&old, &new, transaction.changes()).is_none());
    }

    /// The whole `\r\n` going at once is an ordinary line deletion, and must still be said.
    #[test]
    fn deleting_a_whole_crlf_is_still_describable() {
        let old = Rope::from_str("a\r\nb");
        let transaction = Transaction::change(&old, [(1, 3, None)].into_iter());
        let mut new = old.clone();
        assert!(transaction.apply(&mut new), "the edit applies");

        let described = incremental(&old, &new, transaction.changes()).expect("describable");

        assert_eq!(described.len(), 1);
        assert_eq!(range(&described[0]), ((0, 1), (1, 0)));
    }
}
