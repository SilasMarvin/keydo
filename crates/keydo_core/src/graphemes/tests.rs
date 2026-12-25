use ropey::Rope;

use super::*;

fn find(row: &str, column: usize) -> (usize, usize) {
    let row = Rope::from(row);
    let found = char_at_column(row.slice(..), column, 4);
    (found.char_idx, found.column)
}

#[test]
fn a_column_finds_the_character_that_starts_there() {
    assert_eq!(find("abc", 0), (0, 0));
    assert_eq!(find("abc", 2), (2, 2));
}

#[test]
fn a_column_inside_a_wide_character_or_tab_finds_the_next() {
    // Drawn over columns 0 to 3, 4 and 5, and 6.
    let row = "\t\u{6f22}b";
    assert_eq!(find(row, 1), (1, 4));
    assert_eq!(find(row, 4), (1, 4));
    assert_eq!(find(row, 5), (2, 6));
}

#[test]
fn a_column_past_a_row_finds_its_end() {
    assert_eq!(find("ab", 2), (2, 2));
    assert_eq!(find("ab", 9), (2, 2));
    assert_eq!(find("", 3), (0, 0));
}

#[test]
fn a_tab_is_as_wide_as_what_is_left_to_the_next_stop() {
    let width = |row: &str| visual_width(Rope::from(row).slice(..), 4);
    assert_eq!(width("\t"), 4);
    assert_eq!(width("a\t"), 4);
    assert_eq!(width("abcd\t"), 8);
}

#[test]
fn every_character_is_found_at_the_width_of_the_text_before_it() {
    // Accents that are characters of their own, wide characters, and a tab after each.
    let row = Rope::from("a\u{310}e\u{301}\t\u{4eca}\u{65e5}\tx\u{6f22}\t\ty");
    let row = row.slice(..);
    let mut start = 0;
    while start < row.len_chars() {
        let column = visual_width(row.slice(..start), 4);
        assert_eq!(char_at_column(row, column, 4), CharAtColumn { char_idx: start, column });
        start = next_grapheme_boundary(row, start);
    }
}
