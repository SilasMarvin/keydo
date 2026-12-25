use keydo_core::selection::Selection;
use ropey::Rope;

use super::*;

/// The document after pasting `values` into `selection`.
fn paste_into(
    text: &str,
    selection: Selection,
    values: &[&str],
    placement: PastePlacement,
) -> String {
    pasted(text, selection, values, placement).0
}

/// The document and selection after pasting `values` into `selection`.
fn pasted(
    text: &str,
    selection: Selection,
    values: &[&str],
    placement: PastePlacement,
) -> (String, Selection) {
    let rope = Rope::from(text);
    let values: Vec<String> = values.iter().map(|value| value.to_string()).collect();
    let linewise = !values.is_empty() && values.iter().all(|v| get_line_ending_of_str(v).is_some());

    let transaction =
        plan(&rope, &selection, &values, linewise, placement, LineEnding::LF).expect("a paste");

    let mut document = rope.clone();
    transaction.apply(&mut document);
    let selection = transaction.selection().expect("a pasted selection").clone();

    (document.to_string(), selection)
}

/// The text each range of `selection` covers in `text`.
fn selected(text: &str, selection: &Selection) -> Vec<String> {
    let rope = Rope::from(text);
    let slice = rope.slice(..);
    selection.iter().map(|range| range.fragment(slice).into_owned()).collect()
}

#[test]
fn charwise_paste_lands_on_either_side_of_the_selection() {
    let selection = Selection::single(2, 5);

    assert_eq!(paste_into("aabbbcc", selection.clone(), &["X"], PastePlacement::After), "aabbbXcc");
    assert_eq!(
        paste_into("aabbbcc", selection.clone(), &["X"], PastePlacement::Before),
        "aaXbbbcc"
    );
    assert_eq!(paste_into("aabbbcc", selection, &["X"], PastePlacement::Replace), "aaXcc");
}

#[test]
fn a_bare_cursor_covers_the_grapheme_under_it() {
    // A bare cursor arrives already covering its grapheme, so pasting after it goes
    // after that character and replacing overwrites it.
    let cursor = Selection::single(1, 2);

    assert_eq!(paste_into("abc", cursor.clone(), &["X"], PastePlacement::After), "abXc");
    assert_eq!(paste_into("abc", cursor.clone(), &["X"], PastePlacement::Before), "aXbc");
    assert_eq!(paste_into("abc", cursor, &["X"], PastePlacement::Replace), "aXc");
}

#[test]
fn an_empty_range_pastes_around_the_position_and_replaces_nothing() {
    // At the end of the buffer the range stays empty. Pasting still inserts;
    // replacing has nothing to overwrite.
    let eof = Selection::point(3);

    assert_eq!(paste_into("abc", eof.clone(), &["X"], PastePlacement::After), "abcX");
    assert_eq!(paste_into("abc", eof.clone(), &["X"], PastePlacement::Before), "abcX");
    assert_eq!(paste_into("abc", eof, &["X"], PastePlacement::Replace), "abcX");
}

#[test]
fn linewise_paste_opens_its_own_line() {
    let cursor = Selection::point(6);

    assert_eq!(
        paste_into("one\ntwo\nthree\n", cursor.clone(), &["new\n"], PastePlacement::After),
        "one\ntwo\nnew\nthree\n"
    );
    assert_eq!(
        paste_into("one\ntwo\nthree\n", cursor, &["new\n"], PastePlacement::Before),
        "one\nnew\ntwo\nthree\n"
    );
}

#[test]
fn linewise_paste_below_the_last_line_breaks_it_first() {
    // Without the break the pasted line would be glued onto the end of `two`.
    assert_eq!(
        paste_into("one\ntwo", Selection::point(5), &["new\n"], PastePlacement::After),
        "one\ntwo\nnew\n"
    );
}

#[test]
fn each_cursor_gets_its_own_value() {
    let selection = Selection::point(0).push(Range::point(4));

    assert_eq!(
        paste_into("ab\ncd\n", selection, &["1", "2"], PastePlacement::Before),
        "1ab\nc2d\n"
    );
}

#[test]
fn extra_cursors_reuse_the_last_value() {
    let selection = Selection::point(0).push(Range::point(4));

    assert_eq!(paste_into("ab\ncd\n", selection, &["X"], PastePlacement::Before), "Xab\ncXd\n");
}

#[test]
fn pasted_line_endings_follow_the_buffer() {
    assert_eq!(pasted_text("one\r\ntwo\r\n", false, LineEnding::LF).as_str(), "one\ntwo\n");
}

#[test]
fn the_selection_lands_on_the_pasted_text() {
    // Like helix: the paste is selected, so it can be operated on straight away.
    for placement in [PastePlacement::After, PastePlacement::Before, PastePlacement::Replace] {
        let (document, selection) = pasted("aabbbcc", Selection::single(2, 5), &["XY"], placement);

        assert_eq!(selected(&document, &selection), ["XY"], "{placement:?}");
    }
}

#[test]
fn every_cursor_selects_its_own_paste() {
    let (document, selection) = pasted(
        "ab\ncd\n",
        Selection::point(0).push(Range::point(4)),
        &["1", "22"],
        PastePlacement::Before,
    );

    assert_eq!(document, "1ab\nc22d\n");
    assert_eq!(selected(&document, &selection), ["1", "22"]);
}

#[test]
fn a_linewise_paste_selects_the_lines_it_added() {
    let (document, selection) =
        pasted("one\ntwo\n", Selection::point(0), &["new\n"], PastePlacement::After);

    assert_eq!(document, "one\nnew\ntwo\n");
    assert_eq!(selected(&document, &selection), ["new\n"]);
}

#[test]
fn the_break_that_opens_the_last_line_is_not_part_of_the_selection() {
    // The break ends `two`; only the pasted line itself is the paste.
    let (document, selection) =
        pasted("one\ntwo", Selection::point(5), &["new\n"], PastePlacement::After);

    assert_eq!(document, "one\ntwo\nnew\n");
    assert_eq!(selected(&document, &selection), ["new\n"]);
}
