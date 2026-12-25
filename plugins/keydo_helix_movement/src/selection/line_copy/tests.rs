use keydo_core::test::plain;
use keydo_core::test::print;
use ropey::Rope;

use super::*;

#[track_caller]
fn check(marked: &str, direction: Direction, count: usize, expected: &str) {
    let (text, selection) = print(marked);
    let text = Rope::from(text);
    let copied = copy_selection_on_line(text.slice(..), &selection, direction, count, 4);
    assert_eq!(plain(text, &copied), expected);
}

#[test]
fn a_cursor_is_copied_below_and_above() {
    check("a#[b|]#c\nabc\n", Direction::Forward, 1, "a#(b|)#c\na#[b|]#c\n");
    check("abc\na#[b|]#c\n", Direction::Backward, 1, "a#[b|]#c\na#(b|)#c\n");
}

#[test]
fn a_count_makes_that_many_copies_while_there_are_lines() {
    check("#[a|]#\nb\nc\nd", Direction::Forward, 2, "#(a|)#\n#(b|)#\n#[c|]#\nd");
    check("#[a|]#\nb", Direction::Forward, 9, "#(a|)#\n#[b|]#");
    check("#[a|]#\nb", Direction::Backward, 1, "#[a|]#\nb");
}

#[test]
fn lines_too_short_are_passed_over() {
    check("ab#[c|]#\na\n\nabc", Direction::Forward, 1, "ab#(c|)#\na\n\nab#[c|]#");
    check("ab#[c|]#\na", Direction::Forward, 1, "ab#[c|]#\na");
}

#[test]
fn a_selection_keeps_its_columns_and_direction() {
    check("a#[bc|]#d\nabcd", Direction::Forward, 1, "a#(bc|)#d\na#[bc|]#d");
    check("a#[|bc]#d\nabcd", Direction::Forward, 1, "a#(|bc)#d\na#[|bc]#d");
}

#[test]
fn a_selection_over_lines_is_copied_past_all_of_them() {
    let copied = "a#(b\na|)#b\na#[b\na|]#b\n";
    check("a#[b\na|]#b\nab\nab\n", Direction::Forward, 1, copied);
}

#[test]
fn columns_are_as_drawn() {
    check("\t#[a|]#\n    b", Direction::Forward, 1, "\t#(a|)#\n    #[b|]#");
    check("ab#[c|]#\n字d", Direction::Forward, 1, "ab#(c|)#\n字#[d|]#");
    // Column 1 is inside the wide character.
    check("a#[b|]#\n字\nab", Direction::Forward, 1, "a#(b|)#\n字\na#[b|]#");
}

#[test]
fn copies_already_there_count_and_are_not_made_twice() {
    check("#(a|)#\n#[b|]#\nc\nd\ne", Direction::Forward, 2, "#(a|)#\n#(b|)#\n#(c|)#\n#[d|]#\ne");
    check("#[a|]#\n#(b|)#\nc\nd\ne", Direction::Forward, 2, "#(a|)#\n#(b|)#\n#[c|]#\n#(d|)#\ne");
    check("#[a|]#\nb\nc\n#(d|)#\ne", Direction::Forward, 1, "#(a|)#\n#[b|]#\nc\n#(d|)#\n#(e|)#");
}

#[test]
fn a_large_count_can_be_repeated_over_many_lines() {
    let text = Rope::from("let a;\n".repeat(20_000));
    let mut selection = Selection::single(0, 1);
    for _ in 0..3 {
        selection =
            copy_selection_on_line(text.slice(..), &selection, Direction::Forward, 6_000, 4);
    }
    assert_eq!(selection.len(), 18_001);
    assert_eq!(selection.primary(), Range::new(18_000 * 7, 18_000 * 7 + 1));
}
