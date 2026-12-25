use keydo_core::test::plain;
use keydo_core::test::print;
use ropey::Rope;

use super::Extent::*;
use super::*;

#[track_caller]
fn assert_selects(before: &str, object: TextObject, extent: Extent, count: usize, after: &str) {
    let (text, selection) = print(before);
    let rope = Rope::from(text.as_str());
    let selected = select_textobject(
        rope.slice(..),
        None,
        &LanguageRegistry::default(),
        selection,
        object,
        extent,
        count,
    )
    .expect("not a syntax object");
    assert_eq!(plain(text.as_str(), &selected), after, "{before:?}");
}

/// The chars that `object` selects with a block cursor at `cursor`.
fn span(text: &str, cursor: usize, object: TextObject, extent: Extent) -> (usize, usize) {
    let rope = Rope::from(text);
    let selection = Selection::single(cursor, cursor + 1);
    let range = select_textobject(
        rope.slice(..),
        None,
        &LanguageRegistry::default(),
        selection,
        object,
        extent,
        1,
    )
    .expect("not a syntax object")
    .primary();
    (range.anchor, range.head)
}

#[test]
fn a_word_is_selected_from_anywhere_in_it() {
    let text = "one two.. three";
    for cursor in 4..7 {
        assert_eq!(span(text, cursor, TextObject::Word, Inside), (4, 7));
        assert_eq!(span(text, cursor, TextObject::LongWord, Inside), (4, 9));
        assert_eq!(span(text, cursor, TextObject::LongWord, Around), (4, 10));
    }
    assert_eq!(span(text, 7, TextObject::Word, Inside), (7, 9), "punctuation is its own word");
    assert_eq!(span(text, 0, TextObject::Word, Inside), (0, 3));
    assert_eq!(span(text, 14, TextObject::Word, Inside), (10, 15));
}

#[test]
fn around_a_word_takes_the_space_after_it_or_else_before() {
    assert_eq!(span("one  two\nx", 1, TextObject::Word, Around), (0, 5));
    assert_eq!(span("one  two\nx", 6, TextObject::Word, Around), (3, 8));
    assert_eq!(span("a (b) c", 3, TextObject::Word, Around), (3, 4));
}

#[test]
fn whitespace_holds_no_word() {
    for object in [TextObject::Word, TextObject::LongWord] {
        for extent in [Inside, Around] {
            assert_eq!(span("one two\n", 3, object, extent), (3, 3));
            assert_eq!(span("one two\n", 7, object, extent), (7, 7));
        }
    }
    let empty = select_word(Rope::from("").slice(..), Range::point(0), Inside, false);
    assert_eq!(empty, Range::point(0));
}

#[test]
fn a_combining_mark_does_not_split_a_word() {
    assert_eq!(span("re\u{301}sume\u{301} x", 0, TextObject::Word, Inside), (0, 8));
    assert_eq!(span("re\u{301}sume\u{301} x", 4, TextObject::Word, Inside), (0, 8));
}

#[test]
fn inside_a_paragraph_leaves_out_the_blank_lines_after_it() {
    for (before, after) in [
        ("#[|]#", "#[|]#"),
        ("firs#[t|]#\n\nparagraph\n\n", "#[first\n|]#\nparagraph\n\n"),
        ("second\n\npa#[r|]#agraph\n\n", "second\n\n#[paragraph\n|]#\n"),
        ("#[f|]#irst char\n\n", "#[first char\n|]#\n"),
        ("last char\n#[\n|]#", "#[last char\n|]#\n"),
        ("to line\n#[\n|]#boundary\n\n", "to line\n\n#[boundary\n|]#\n"),
        ("to empty\n\n#[p|]#aragraph\n\n", "to empty\n\n#[paragraph\n|]#\n"),
        ("one\ntw#[o|]#", "#[one\ntwo|]#"),
    ] {
        assert_selects(before, TextObject::Paragraph, Inside, 1, after);
    }
}

#[test]
fn around_a_paragraph_takes_the_blank_lines_after_it() {
    for (before, after) in [
        ("#[|]#", "#[|]#"),
        ("firs#[t|]#\n\nparagraph\n\n", "#[first\n\n|]#paragraph\n\n"),
        ("second\n\npa#[r|]#agraph\n\n", "second\n\n#[paragraph\n\n|]#"),
        ("last char\n#[\n|]#", "#[last char\n\n|]#"),
        ("to line\n#[\n|]#boundary\n\n", "to line\n\n#[boundary\n\n|]#"),
    ] {
        assert_selects(before, TextObject::Paragraph, Around, 1, after);
    }
}

#[test]
fn a_count_selects_that_many_paragraphs() {
    for before in ["two\n\n#[p|]#ar\n\nlast\n\n", "two\n#[\n|]#par\n\nlast\n\n"] {
        assert_selects(before, TextObject::Paragraph, Inside, 2, "two\n\n#[par\n\nlast\n|]#\n");
    }
}

#[test]
fn a_pair_is_selected_with_or_without_its_delimiters() {
    let object = TextObject::Pair(Pair::Of('('));
    assert_selects("f(a#[b|]#c)", object, Inside, 1, "f(#[abc|]#)");
    assert_selects("f(a#[b|]#c)", object, Around, 1, "f#[(abc)|]#");
    assert_selects("f(a#[|b]#c)", object, Inside, 1, "f(#[|abc]#)");
    assert_selects("a#[b|]#c", object, Inside, 1, "a#[b|]#c");
}

#[test]
fn nothing_is_inside_an_empty_pair() {
    assert_eq!(span("f()", 1, TextObject::Pair(Pair::Of('(')), Inside), (2, 2));
}

#[test]
fn from_the_end_of_the_text_only_the_last_paragraph_is_selected() {
    let paragraph = |text: &str| {
        let rope = Rope::from(text);
        select_paragraph(rope.slice(..), Range::point(rope.len_chars()), Inside, 1)
    };
    assert_eq!(paragraph("one\n\nlast\n"), Range::new(5, 10));
    assert_eq!(paragraph("one\n\nlast\n\n"), Range::new(5, 10));
    assert_selects("one\n\nla#[s|]#t\n", TextObject::Paragraph, Inside, 2, "#[one\n\nlast\n|]#");
}
