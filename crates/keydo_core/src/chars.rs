//! Categorizing a `char`, and finding the run of them that makes a word.

use ropey::RopeSlice;

use crate::line_ending::LineEnding;

/// The word `char_idx` is inside, or an empty range when it is not inside one.
///
/// A word is a run of [`char_is_word`], not a UAX #29 word. A newline is not one, so this
/// never reaches onto another line.
pub fn word_at(text: RopeSlice, char_idx: usize) -> std::ops::Range<usize> {
    let len = text.len_chars();
    if len == 0 {
        return 0..0;
    }
    // A cursor at the end of a buffer sits past its last character.
    let at = char_idx.min(len - 1);
    if !char_is_word(text.char(at)) {
        return at..at;
    }
    let mut start = at;
    while start > 0 && char_is_word(text.char(start - 1)) {
        start -= 1;
    }
    let mut end = at + 1;
    while end < len && char_is_word(text.char(end)) {
        end += 1;
    }
    start..end
}

#[derive(Debug, Eq, PartialEq)]
pub enum CharCategory {
    Whitespace,
    Eol,
    Word,
    Punctuation,
    Unknown,
}

#[inline]
pub fn categorize_char(ch: char) -> CharCategory {
    if char_is_line_ending(ch) {
        CharCategory::Eol
    } else if ch.is_whitespace() {
        CharCategory::Whitespace
    } else if char_is_word(ch) {
        CharCategory::Word
    } else if char_is_punctuation(ch) {
        CharCategory::Punctuation
    } else {
        CharCategory::Unknown
    }
}

/// Determine whether a character is a line ending.
#[inline]
pub fn char_is_line_ending(ch: char) -> bool {
    LineEnding::from_char(ch).is_some()
}

/// Determine whether a character qualifies as (non-line-break)
/// whitespace.
#[inline]
pub fn char_is_whitespace(ch: char) -> bool {
    // TODO: this is a naive binary categorization of whitespace
    // characters.  For display, word wrapping, etc. we'll need a better
    // categorization based on e.g. breaking vs non-breaking spaces
    // and whether they're zero-width or not.
    match ch {
        //'\u{1680}' | // Ogham Space Mark (here for completeness, but usually displayed as a dash, not as whitespace)
        '\u{0009}' | // Character Tabulation
        '\u{0020}' | // Space
        '\u{00A0}' | // No-break Space
        '\u{180E}' | // Mongolian Vowel Separator
        '\u{202F}' | // Narrow No-break Space
        '\u{205F}' | // Medium Mathematical Space
        '\u{3000}' | // Ideographic Space
        '\u{FEFF}'   // Zero Width No-break Space
        => true,

        // En Quad, Em Quad, En Space, Em Space, Three-per-em Space,
        // Four-per-em Space, Six-per-em Space, Figure Space,
        // Punctuation Space, Thin Space, Hair Space, Zero Width Space.
        ch if ('\u{2000}' ..= '\u{200B}').contains(&ch) => true,

        _ => false,
    }
}

#[inline]
pub fn char_is_punctuation(ch: char) -> bool {
    use unicode_general_category::GeneralCategory;
    use unicode_general_category::get_general_category;

    matches!(
        get_general_category(ch),
        GeneralCategory::OtherPunctuation
            | GeneralCategory::OpenPunctuation
            | GeneralCategory::ClosePunctuation
            | GeneralCategory::InitialPunctuation
            | GeneralCategory::FinalPunctuation
            | GeneralCategory::ConnectorPunctuation
            | GeneralCategory::DashPunctuation
            | GeneralCategory::MathSymbol
            | GeneralCategory::CurrencySymbol
            | GeneralCategory::ModifierSymbol
    )
}

#[inline]
pub fn char_is_word(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

#[cfg(test)]
mod test {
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
        #[cfg(not(feature = "unicode-lines"))]
        const EOL_TEST_CASE: &str = "\n";
        #[cfg(feature = "unicode-lines")]
        const EOL_TEST_CASE: &str = "\n\u{000B}\u{000C}\u{0085}\u{2028}\u{2029}";
        const WORD_TEST_CASE: &str = "_hello_world_あいうえおー1234567890１２３４５６７８９０";
        const PUNCTUATION_TEST_CASE: &str = "!\"#$%&\'()*+,-./:;<=>?@[\\]^`{|}~！”＃＄％＆’（）＊＋、。：；＜＝＞？＠「」＾｀｛｜｝～";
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
}
