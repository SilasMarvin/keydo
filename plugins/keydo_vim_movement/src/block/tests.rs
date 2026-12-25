use ropey::Rope;

use super::*;

fn block_of(text: &str, anchor: usize, cursor: usize) -> Vec<Option<String>> {
    let rope = Rope::from_str(text);
    let text = Text::new(rope.slice(..));
    let block = Block::of(text, Caret { anchor, cursor, column: None }, 4);
    let on_line = |line| block.on_line(text, line).map(|(start, end)| text.string(start, end));
    (block.first..=block.last).map(on_line).collect()
}

#[test]
fn corners_can_be_either_way_around() {
    let expected = ["b", "e"].map(|it| Some(it.to_owned()));
    assert_eq!(block_of("abc\ndef\n", 1, 5), expected);
    assert_eq!(block_of("abc\ndef\n", 5, 1), expected);
}

#[test]
fn columns_are_as_drawn() {
    // The tab is drawn over columns 0 to 3.
    let expected = [Some("x".to_owned()), Some("e".to_owned())];
    assert_eq!(block_of("\txy\nabcdef\n", 1, 8), expected);
    // The wide character takes two.
    let expected = [Some("b".to_owned()), Some("c".to_owned())];
    assert_eq!(block_of("\u{6f22}b\nabcd\n", 1, 5), expected);
}

#[test]
fn a_line_that_ends_before_the_block_has_none_of_it() {
    let expected = [Some("cd".to_owned()), None, Some("gh".to_owned())];
    assert_eq!(block_of("abcd\na\nefgh\n", 2, 10), expected);
}
