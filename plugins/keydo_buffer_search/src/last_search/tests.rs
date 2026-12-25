use ropey::Rope;

use super::*;

fn start(from: usize, direction: Direction, count: usize) -> Option<usize> {
    let text = Rope::from_str("ab ab ab\n");
    let search = LastSearch::new("ab", Direction::Forward).expect("a search");
    search.nth(text.slice(..), from, direction, count).map(|found| found.start)
}

#[test]
fn a_match_at_the_cursor_is_passed_over() {
    assert_eq!(start(0, Direction::Forward, 1), Some(3));
    assert_eq!(start(6, Direction::Backward, 1), Some(3));
}

#[test]
fn a_match_the_cursor_is_inside_of_is_behind_it() {
    assert_eq!(start(4, Direction::Backward, 1), Some(3));
}

#[test]
fn counts_go_around_the_ends() {
    assert_eq!(start(0, Direction::Forward, 3), Some(0));
    assert_eq!(start(3, Direction::Forward, 5), Some(0));
    assert_eq!(start(0, Direction::Backward, 1), Some(6));
    assert_eq!(start(3, Direction::Backward, 5), Some(6));
    assert_eq!(start(0, Direction::Forward, 0), Some(3));
}

#[test]
fn a_pattern_that_is_no_regex_is_no_search() {
    assert!(LastSearch::new("(", Direction::Forward).is_none());
    assert!(LastSearch::new("", Direction::Forward).is_none());
}
