use super::*;
use crate::transaction::Transaction;

fn rope(text: &str) -> Rope {
    Rope::from(text)
}

#[test]
fn formatted_text_takes_the_buffer_line_ending() {
    let crlf =
        formatted(&rope("a\r\nb\r\n"), FormatOutput::Text(rope("A\nB\r\n")), LineEnding::Crlf);
    assert_eq!(crlf.expect("fits").to_string(), "A\r\nB\r\n");

    let lf = formatted(&rope("a\n"), FormatOutput::Text(rope("A\r\nB\r\n")), LineEnding::LF);
    assert_eq!(lf.expect("fits").to_string(), "A\nB\n");
}

#[test]
fn formatted_text_in_a_cr_file_is_left_as_given() {
    let cr = formatted(&rope("a\rb"), FormatOutput::Text(rope("A\nB")), LineEnding::CR);
    assert_eq!(cr.expect("fits").to_string(), "A\nB");
}

#[test]
fn unchanged_output_keeps_the_text() {
    let text = rope("a\r\n");
    let same = formatted(&text, FormatOutput::Unchanged, LineEnding::LF).expect("fits");
    assert_eq!(same, text, "no normalising of text the formatter left alone");
}

#[test]
fn changes_apply_to_the_text_they_were_measured_on() {
    let text = rope("ab\n");
    let txn = Transaction::change(&text, [(0, 1, Some("A".into()))].into_iter());
    let applied = formatted(&text, FormatOutput::Changes(txn.changes().clone()), LineEnding::LF);
    assert_eq!(applied.expect("fits").to_string(), "Ab\n");
}

#[test]
fn changes_for_another_length_are_refused() {
    let other = rope("abc\n");
    let txn = Transaction::change(&other, [(0, 1, Some("A".into()))].into_iter());
    let refused =
        formatted(&rope("ab\n"), FormatOutput::Changes(txn.changes().clone()), LineEnding::LF);
    assert_eq!(refused.expect_err("does not fit"), "its changes do not fit the text");
}
