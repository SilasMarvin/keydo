use super::*;

#[test]
fn the_word_under_the_cursor_is_the_whole_identifier() {
    let rope = ropey::Rope::from_str("let total_count = 1;\n");
    let text = rope.slice(..);

    for (at, which) in [(4, "at its start"), (9, "in the middle"), (14, "on its last char")] {
        assert_eq!(text.slice(word_at(text, at)), "total_count", "{which}");
    }
}

#[test]
fn a_cursor_on_punctuation_is_inside_no_word() {
    let rope = ropey::Rope::from_str("a + b\n");
    assert!(word_at(rope.slice(..), 2).is_empty());
}

#[test]
fn an_empty_text_holds_no_word() {
    let rope = ropey::Rope::from_str("");
    assert!(word_at(rope.slice(..), 0).is_empty());
}

#[test]
fn a_cursor_past_the_end_still_finds_the_last_word() {
    let rope = ropey::Rope::from_str("value");
    let text = rope.slice(..);
    assert_eq!(text.slice(word_at(text, 99)), "value");
}

#[test]
fn test_categorize() {
    const EOL_TEST_CASE: &str = "\n\r";
    const WORD_TEST_CASE: &str = "_hello_world_あいうえおー1234567890１２３４５６７８９０";
    const PUNCTUATION_TEST_CASE: &str =
        "!\"#$%&\'()*+,-./:;<=>?@[\\]^`{|}~！”＃＄％＆’（）＊＋、。：；＜＝＞？＠「」＾｀｛｜｝～";
    const WHITESPACE_TEST_CASE: &str = "  　   ";

    for ch in EOL_TEST_CASE.chars() {
        assert_eq!(CharCategory::Eol, categorize_char(ch));
    }

    for ch in WHITESPACE_TEST_CASE.chars() {
        assert_eq!(
            CharCategory::Whitespace,
            categorize_char(ch),
            "Testing '{}', but got `{:?}` instead of `Category::Whitespace`",
            ch,
            categorize_char(ch)
        );
    }

    for ch in WORD_TEST_CASE.chars() {
        assert_eq!(
            CharCategory::Word,
            categorize_char(ch),
            "Testing '{}', but got `{:?}` instead of `Category::Word`",
            ch,
            categorize_char(ch)
        );
    }

    for ch in PUNCTUATION_TEST_CASE.chars() {
        assert_eq!(
            CharCategory::Punctuation,
            categorize_char(ch),
            "Testing '{}', but got `{:?}` instead of `Category::Punctuation`",
            ch,
            categorize_char(ch)
        );
    }
}
