use ropey::RopeSlice;

use crate::rope::RegexOptions;
use crate::rope::RopeRegex;
use crate::rope::RopeSliceExt;

#[test]
fn a_search_stays_inside_its_byte_range_and_reports_absolute_offsets() {
    let text = ropey::Rope::from_str("ab ab ab");
    let re = RopeRegex::new("ab").unwrap();

    let found: Vec<_> = re.find_iter(text.slice(..), 2..8).collect();

    assert_eq!(found, [3..5, 6..8]);
    assert_eq!(re.find(text.slice(..), 4..8), Some(6..8));
    assert!(!re.is_match(text.slice(..), 2..3));
}

#[test]
fn anchors_see_the_text_before_the_range() {
    let text = ropey::Rope::from_str("one two");
    let inside_word = RopeRegex::new(r"\bwo").unwrap();
    let start = RopeRegex::new("^two").unwrap();

    assert_eq!(inside_word.find(text.slice(..), 5..7), None);
    assert_eq!(start.find(text.slice(..), 4..7), None);
    assert_eq!(RopeRegex::new(r"\btwo").unwrap().find(text.slice(..), 4..7), Some(4..7));
}

#[test]
fn multi_line_anchors_match_at_each_line() {
    let text = ropey::Rope::from_str("a\nb\n");
    let options = RegexOptions::default().with_multi_line(true);
    let start = RopeRegex::with_options("^", options).unwrap();

    let found: Vec<_> = start.find_iter(text.slice(..), 0..text.len_bytes()).collect();

    assert_eq!(found, [0..0, 2..2, 4..4]);
}

#[test]
fn case_insensitive_matches_either_case() {
    let text = ropey::Rope::from_str("Hello");
    let options = RegexOptions::default().with_case_insensitive(true);

    assert!(RopeRegex::with_options("hello", options).unwrap().is_match(text.slice(..), 0..5));
    assert!(!RopeRegex::new("hello").unwrap().is_match(text.slice(..), 0..5));
}

#[test]
fn a_pattern_that_is_not_a_regex_is_an_error() {
    assert!(RopeRegex::new("(").is_err());
}

#[test]
fn starts_with() {
    assert!(RopeSlice::from("asdf").starts_with("a"));
}

#[test]
fn ends_with() {
    assert!(RopeSlice::from("asdf").ends_with("f"));
}

#[test]
fn char_boundaries() {
    let ascii = RopeSlice::from("ascii");
    // When the given index lies on a character boundary, the index should not change.
    for byte_idx in 0..=ascii.len_bytes() {
        assert_eq!(ascii.floor_char_boundary(byte_idx), byte_idx);
        assert_eq!(ascii.ceil_char_boundary(byte_idx), byte_idx);
        assert!(ascii.is_char_boundary(byte_idx));
    }

    // This is a polyfill of a method of this trait which was replaced by ceil_char_boundary.
    // It returns the _character index_ of the given byte index, rounding up if it does not
    // already lie on a character boundary.
    fn byte_to_next_char(slice: RopeSlice, byte_idx: usize) -> usize {
        slice.byte_to_char(slice.ceil_char_boundary(byte_idx))
    }

    for i in 0..=6 {
        assert_eq!(byte_to_next_char(RopeSlice::from("foobar"), i), i);
    }
    for char_idx in 0..10 {
        let len = "😆".len();
        assert_eq!(
            byte_to_next_char(RopeSlice::from("😆😆😆😆😆😆😆😆😆😆"), char_idx * len),
            char_idx
        );
        for i in 1..=len {
            assert_eq!(
                byte_to_next_char(RopeSlice::from("😆😆😆😆😆😆😆😆😆😆"), char_idx * len + i),
                char_idx + 1
            );
        }
    }
}

#[test]
fn grapheme_boundaries() {
    let ascii = RopeSlice::from("ascii");
    // When the given index lies on a grapheme boundary, the index should not change.
    for byte_idx in 0..=ascii.len_bytes() {
        assert_eq!(ascii.floor_char_boundary(byte_idx), byte_idx);
        assert_eq!(ascii.ceil_char_boundary(byte_idx), byte_idx);
        assert!(ascii.is_grapheme_boundary(byte_idx));
    }

    // 🏴‍☠️: U+1F3F4 U+200D U+2620 U+FE0F
    // 13 bytes, hex: f0 9f 8f b4 + e2 80 8d + e2 98 a0 + ef b8 8f
    let g = RopeSlice::from("🏴‍☠️\r\n");
    let emoji_len = "🏴‍☠️".len();
    let end = g.len_bytes();

    for byte_idx in 0..emoji_len {
        assert_eq!(g.floor_grapheme_boundary(byte_idx), 0);
    }
    for byte_idx in emoji_len..end {
        assert_eq!(g.floor_grapheme_boundary(byte_idx), emoji_len);
    }
    assert_eq!(g.floor_grapheme_boundary(end), end);

    assert_eq!(g.ceil_grapheme_boundary(0), 0);
    for byte_idx in 1..=emoji_len {
        assert_eq!(g.ceil_grapheme_boundary(byte_idx), emoji_len);
    }
    for byte_idx in emoji_len + 1..=end {
        assert_eq!(g.ceil_grapheme_boundary(byte_idx), end);
    }

    assert!(g.is_grapheme_boundary(0));
    assert!(g.is_grapheme_boundary(emoji_len));
    assert!(g.is_grapheme_boundary(end));
    for byte_idx in (1..emoji_len).chain(emoji_len + 1..end) {
        assert!(!g.is_grapheme_boundary(byte_idx));
    }
}
