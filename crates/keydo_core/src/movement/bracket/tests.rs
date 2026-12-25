use std::sync::LazyLock;

use ropey::Rope;

use super::*;
use crate::catalog::Entry;
use crate::syntax::LanguageRegistry;
use crate::syntax::config::LanguageConfig;

static LANGUAGES: LazyLock<LanguageRegistry> = LazyLock::new(|| {
    LanguageRegistry::new(LanguageConfig::bundled()).expect("the bundled languages load")
});

fn parse(language: &str, text: &Rope) -> Option<Syntax> {
    let id = LANGUAGES.language_for_name(language).expect("a built-in language");
    let syntax = Syntax::new(text.slice(..), id, &LANGUAGES).ok();
    if syntax.is_none() {
        crate::test::skip_without_grammar(language);
    }
    syntax
}

/// `marked` without each `¦`, and where the bracket after it is.
fn marked(marked: &str) -> (Rope, Vec<usize>) {
    let mut text = String::new();
    let mut at = Vec::new();
    for ch in marked.chars() {
        if ch == '¦' { at.push(text.chars().count()) } else { text.push(ch) }
    }
    (Rope::from(text), at)
}

#[track_caller]
fn assert_pairs(source: &str) {
    assert_pairs_in("rust", source);
}

#[track_caller]
fn assert_pairs_in(language: &str, source: &str) {
    let (text, at) = marked(source);
    let Some(syntax) = parse(language, &text) else { return };
    let [open, close] = at[..] else { panic!("two brackets marked") };
    assert_eq!(matching_bracket(text.slice(..), Some(&syntax), open), Some(close), "{source}");
    assert_eq!(matching_bracket(text.slice(..), Some(&syntax), close), Some(open), "{source}");
}

#[track_caller]
fn assert_alone(source: &str) {
    let (text, at) = marked(source);
    let Some(syntax) = parse("rust", &text) else { return };
    for pos in at {
        assert_eq!(matching_bracket(text.slice(..), Some(&syntax), pos), None, "{source}");
    }
}

#[test]
fn brackets_in_strings_do_not_count_against_those_in_code() {
    assert_pairs("fn f() { g¦(\")\", ')'¦); }");
    assert_pairs("fn f() ¦{ g(\"}\"); ¦}");
}

#[test]
fn angle_brackets_match_only_where_the_grammar_pairs_them() {
    assert_pairs("fn f(a: Vec¦<Vec<u8>¦>) {}");
    assert_alone("fn f(a: Vec<u8>) -¦> bool { 1 ¦< 2 && 3 ¦> 2 }");
}

#[test]
fn a_bracket_in_a_comment_or_string_matches_only_one_like_it() {
    assert_pairs("// a ¦(b\n// c¦) d\nfn f() {}");
    assert_pairs("const A: &str = \"a ¦[b¦]\";");
    assert_alone("fn f() { g(\"¦(\"); }");
}

#[test]
fn brackets_beside_each_other_match_in_turn() {
    assert_pairs("macro_rules! m { ¦(a¦) => {}; (b) => {}; }");
    assert_pairs("macro_rules! m { (a) => {}; ¦(b¦) => {}; }");
}

#[test]
fn a_bracket_that_ends_a_comment_or_macro_matches() {
    assert_pairs("// see ¦(foo¦)\nfn f() {}");
    assert_pairs("// a Vec¦<u8¦>\nfn f() {}");
    assert_pairs("fn f() { println!¦(\"{}\", a[1]¦) }");
    assert_pairs("fn f() { g¦(a¦)(b) }");
    assert_pairs("fn f() { g(a)¦(b¦) }");
}

#[test]
fn code_that_does_not_parse_still_matches_by_the_text() {
    assert_pairs("fn f() { let = ¦(1 + ; 2¦) }");
    assert_pairs("fn f() { matches!(x, A ¦{ b, .. ¦} if b > 1); }");
}

#[test]
fn a_bracket_beside_an_empty_node_matches() {
    assert_pairs_in("typescript", "function f(p: ¦{a: string¦}): void {}");
    assert_pairs_in("html", "<script src=\"a.js\">¦</script¦>");
}

#[test]
fn only_drawing_gives_up_on_a_bracket_far_away() {
    let far = SEARCH_LIMIT + 10;
    let text = Rope::from(format!("({})", " ".repeat(far)));
    let text = text.slice(..);
    assert_eq!(matching_bracket(text, None, 0), Some(far + 1));
    assert_eq!(matching_bracket(text, None, far + 1), Some(0));
    assert_eq!(nearby_matching_bracket(text, None, 0), None);
}

#[test]
fn nothing_matches_a_bracket_left_open_or_a_place_past_the_end() {
    assert_alone("fn f¦(");
    let text = Rope::from("(a)");
    assert_eq!(matching_bracket(text.slice(..), None, 3), None);
    assert_eq!(matching_bracket(text.slice(..), None, 1), None);
}
