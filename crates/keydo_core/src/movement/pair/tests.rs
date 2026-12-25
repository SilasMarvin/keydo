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

/// `marked` without its `¦`s, and the chars they were before.
fn unmark(marked: &str) -> (Rope, Vec<usize>) {
    let mut text = String::new();
    let mut at = Vec::new();
    for ch in marked.chars() {
        if ch == '¦' { at.push(text.chars().count()) } else { text.push(ch) }
    }
    (Rope::from(text), at)
}

/// Asserts what `pair` is around the cursor, which `‸` precedes. `¦` precedes each delimiter
/// expected, with none for no pair.
#[track_caller]
fn assert_around(language: Option<&str>, marked: &str, pair: Pair, count: usize) {
    let cursor = marked.chars().filter(|&ch| ch != '¦').position(|ch| ch == '‸').expect("a cursor");
    let (text, expected) = unmark(&marked.replace('‸', ""));
    let syntax = match language {
        Some(language) => match parse(language, &text) {
            Some(syntax) => Some(syntax),
            None => return,
        },
        None => None,
    };
    let mut search = PairSearch::new(text.slice(..), syntax.as_ref(), pair, count);
    let found = search.around(Range::new(cursor, cursor + 1));
    let found = found.map_or(vec![], |pair| vec![pair.open, pair.close]);
    assert_eq!(found, expected, "{marked}");
}

fn plain(marked: &str, pair: Pair, count: usize) {
    assert_around(None, marked, pair, count);
}

fn rust(marked: &str, pair: Pair, count: usize) {
    assert_around(Some("rust"), marked, pair, count);
}

#[test]
fn either_side_of_a_bracket_names_the_pair() {
    assert_eq!(delimiters('('), ('(', ')'));
    assert_eq!(delimiters(')'), ('(', ')'));
    assert_eq!(delimiters('"'), ('"', '"'));
    for ch in ['(', ')'] {
        plain("a ¦(b ‸c¦) d", Pair::Of(ch), 1);
    }
}

#[test]
fn a_bracket_pair_is_found_from_its_own_brackets() {
    plain("a ‸¦(b c¦) d", Pair::Of('('), 1);
    plain("a ¦(b c‸¦) d", Pair::Of('('), 1);
}

#[test]
fn a_count_goes_that_many_pairs_out() {
    plain("(a ¦(b (c) ‸d¦) e)", Pair::Of('('), 1);
    plain("¦(a (b (c) ‸d) e¦)", Pair::Of('('), 2);
    plain("(a (b (c) ‸d) e)", Pair::Of('('), 3);
}

#[test]
fn pairs_beside_the_cursor_are_passed_over() {
    plain("¦(a (b) ‸c (d)¦)", Pair::Of('('), 1);
    plain("(a) ‸b (c)", Pair::Of('('), 1);
    plain("a) ‸b (c", Pair::Of('('), 1);
}

#[test]
fn the_closest_pair_is_of_any_bracket() {
    plain("(a ¦[b {c} ‸d¦] e)", Pair::Closest, 1);
    plain("¦(a [b {c} ‸d] e¦)", Pair::Closest, 2);
    plain("a ‸b", Pair::Closest, 1);
}

#[test]
fn the_closest_pair_is_around_all_that_is_selected_and_more_than_it() {
    let text = Rope::from("(a [b c] d)");
    let closest = |start, end| {
        PairSearch::new(text.slice(..), None, Pair::Closest, 1).around(Range::new(start, end))
    };
    assert_eq!(closest(4, 7), Some(FoundPair { open: 3, close: 7 }), "what is inside the brackets");
    assert_eq!(closest(3, 8), Some(FoundPair { open: 0, close: 10 }), "the brackets themselves");
    assert_eq!(closest(1, 5), Some(FoundPair { open: 0, close: 10 }), "across a bracket");
    assert_eq!(closest(0, 11), None);
}

#[test]
fn a_quote_without_a_tree_pairs_with_the_nearest_on_each_side() {
    plain("say ¦\"a ‸b¦\" c", Pair::Of('"'), 1);
    plain("¦*a *b ‸c* d¦*", Pair::Of('*'), 2);
    plain("say \"a ‸b", Pair::Of('"'), 1);
    plain("say ‸\"a b\"", Pair::Of('"'), 1);
    plain("say \"a ‸b\"", Pair::Closest, 1);
}

#[test]
fn a_string_is_found_from_its_quotes_and_past_escaped_ones() {
    rust(r#"const A: &str = ‸¦"a¦";"#, Pair::Of('"'), 1);
    rust(r#"const A: &str = ¦"a‸¦";"#, Pair::Of('"'), 1);
    rust(r#"const A: &str = ¦"a \"‸b\" c¦";"#, Pair::Of('"'), 1);
    rust(r##"const A: &str = r#¦"a "‸b" c¦"#;"##, Pair::Of('"'), 1);
}

#[test]
fn code_between_strings_is_not_in_quotes() {
    rust(r#"fn f() { g("a", ‸b, "c"); }"#, Pair::Of('"'), 1);
}

#[test]
fn quotes_in_a_comment_pair_by_the_text() {
    rust("const A: &str = \"x\";\n// say ¦\"a ‸b¦\" c\nfn f() {}", Pair::Of('"'), 1);
}

#[test]
fn the_closest_pair_counts_quotes_the_grammar_pairs() {
    rust(r#"fn f() { g(¦"a ‸b¦"); }"#, Pair::Closest, 1);
    rust(r#"fn f() { g¦("a ‸b"¦); }"#, Pair::Closest, 2);
    rust(r#"fn f() ¦{ g("a ‸b"); ¦}"#, Pair::Closest, 3);
    rust("fn f() { g(¦|a, ‸b¦| a); }", Pair::Closest, 1);
    rust(r##"fn f() { g¦(r#"a ‸b"#¦); }"##, Pair::Closest, 2);
}

#[test]
fn a_string_in_a_macro_is_one_pair() {
    rust(r#"fn f() { println!(¦"a ‸b¦"); }"#, Pair::Closest, 1);
    rust(r#"fn f() { println!¦("a ‸b"¦); }"#, Pair::Closest, 2);
}

#[test]
fn brackets_in_strings_and_operators_do_not_pair_with_code() {
    rust(r#"fn f() { g¦(")", ‸a, "("¦); }"#, Pair::Of('('), 1);
    rust(r#"fn f() { g¦("a) ‸b"¦); }"#, Pair::Of('('), 1);
    rust("fn f() -> bool { 1 < 2 && ‸a > 3 }", Pair::Of('<'), 1);
    rust("fn f(a: Vec¦<‸u8¦>) {}", Pair::Of('<'), 1);
}

#[test]
fn a_string_that_starts_an_expression_does_not_open_it() {
    rust(r#"fn f() { "a" ‸+ "b" }"#, Pair::Of('"'), 1);
    rust(r#"fn f() { "" ‸+ "" }"#, Pair::Of('"'), 1);
}

#[test]
fn a_pair_is_not_sought_past_the_end() {
    let text = Rope::from("(a)");
    for pair in [Pair::Closest, Pair::Of('('), Pair::Of('"')] {
        let mut search = PairSearch::new(text.slice(..), None, pair, 1);
        assert_eq!(search.around(Range::point(3)), None);
        let empty = Rope::new();
        let mut search = PairSearch::new(empty.slice(..), None, pair, 1);
        assert_eq!(search.around(Range::point(0)), None);
    }
}

#[test]
fn an_operator_made_of_quotes_is_no_pair() {
    rust("fn f() ¦{ if a ‸|| b {} ¦}", Pair::Closest, 1);
    rust("fn f() { if a ‸|| b {} }", Pair::Of('|'), 1);
}

#[test]
fn a_triple_quoted_string_is_found_from_any_of_its_quotes() {
    for marked in ["x = ‸\"\"¦\"a¦\"\"\"", "x = \"\"¦\"a¦\"‸\"\"", "x = \"\"¦\"‸¦\"\"\""]
    {
        assert_around(Some("python"), marked, Pair::Closest, 1);
        assert_around(Some("python"), marked, Pair::Of('"'), 1);
    }
}

#[test]
fn a_string_in_a_template_is_closest() {
    assert_around(Some("javascript"), "f(¦`a ‸b ${\"c\"}¦`)", Pair::Closest, 1);
    assert_around(Some("javascript"), "f(`a ${¦\"‸c¦\"}`)", Pair::Closest, 1);
}

#[test]
fn brackets_of_different_kinds_that_cross_do_not_hide_one_another() {
    plain("a < b ¦{ c > ‸d ¦}", Pair::Closest, 1);
}

#[test]
fn a_long_pair_is_still_the_closest() {
    plain(&format!("{{ ¦[‸{}¦] }}", "a".repeat(20_000)), Pair::Closest, 1);
    rust(&format!("fn f() {{ [¦(‸1{}¦)]; }}", ", 1".repeat(9_000)), Pair::Closest, 1);
}

#[test]
fn a_pair_that_is_selected_can_be_asked_for() {
    let text = Rope::from("((a))");
    let mut search = PairSearch::new(text.slice(..), None, Pair::Closest, 1);
    assert_eq!(search.around_or_selected(Range::new(1, 4)), Some(FoundPair { open: 1, close: 3 }));
    let mut search = PairSearch::new(text.slice(..), None, Pair::Closest, 1);
    assert_eq!(search.around(Range::new(1, 4)), Some(FoundPair { open: 0, close: 4 }));
}

/// One search over many ranges skips what it has passed, and must still find what a new one does.
#[test]
fn ranges_searched_together_find_what_each_finds_alone() {
    let mut seed = 7u64;
    let mut random = |below: usize| {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (seed >> 33) as usize % below
    };
    for _ in 0..500 {
        let text: String = (0..40).map(|_| ['(', ')', '[', ']', 'a', ' '][random(6)]).collect();
        let text = Rope::from(text);
        let mut ranges = Vec::new();
        let mut at = 0;
        while at < 38 {
            let start = at + random(4);
            at = (start + 1 + random(3)).min(40);
            ranges.push(Range::new(start, at));
        }
        for pair in [Pair::Closest, Pair::Of('(')] {
            for count in 1..3 {
                let new = || PairSearch::new(text.slice(..), None, pair, count);
                let mut together = new();
                for &range in &ranges {
                    let found = together.around(range);
                    assert_eq!(found, new().around(range), "{text} {pair:?} {count} {range:?}");
                }
                let mut backward = new();
                for &range in ranges.iter().rev() {
                    let found = backward.around(range);
                    assert_eq!(found, new().around(range), "{text} {pair:?} {count} {range:?}");
                }
            }
        }
    }
}

#[test]
fn a_range_with_nothing_in_it_is_the_character_after_it() {
    let text = Rope::from("a (b (c) d)");
    for at in 0..text.len_chars() {
        for count in 1..3 {
            let mut search = PairSearch::new(text.slice(..), None, Pair::Of('('), count);
            let point = search.around(Range::point(at));
            assert_eq!(point, search.around(Range::new(at, at + 1)), "{at} {count}");
        }
    }
}
