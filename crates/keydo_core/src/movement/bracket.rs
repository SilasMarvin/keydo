//! Finding the bracket that matches another, by the syntax tree where there is one.

use ropey::RopeSlice;
use tree_house::tree_sitter::Node;

use crate::syntax::Syntax;

pub(super) const BRACKETS: [(char, char); 9] = [
    ('(', ')'),
    ('{', '}'),
    ('[', ']'),
    ('<', '>'),
    ('\u{2018}', '\u{2019}'), // ‘ ’
    ('\u{201C}', '\u{201D}'), // “ ”
    ('\u{00AB}', '\u{00BB}'), // « »
    ('\u{300C}', '\u{300D}'), // 「 」
    ('\u{FF08}', '\u{FF09}'), // （ ）
];

/// Cap on how many characters or sibling nodes a search looks at while drawing, so a pathological
/// document can't stall it (same limit as helix).
const SEARCH_LIMIT: usize = 16384;

/// Cap on how far apart two brackets the syntax tree does not pair can be.
pub(super) const BRACKET_LIMIT: usize = 1 << 18;

/// The brackets `ch` is one of.
pub(super) fn bracket_pair(ch: char) -> Option<(char, char)> {
    BRACKETS.into_iter().find(|&(open, close)| open == ch || close == ch)
}

/// The char index of the bracket matching the one at `pos`. `None` when `pos` is not on a bracket,
/// is past the end, or has no match near enough.
///
/// With a syntax tree, brackets the grammar pairs match each other. Others match by counting
/// through the text, as all do without a tree, but only one in the same kind of place: a bracket
/// in a comment never matches one in code, and a `<` the grammar does not pair is an operator.
pub fn matching_bracket(text: RopeSlice, syntax: Option<&Syntax>, pos: usize) -> Option<usize> {
    matching_bracket_within(text, syntax, pos, BRACKET_LIMIT)
}

/// [`matching_bracket`], near enough to look for on every frame.
pub(crate) fn nearby_matching_bracket(
    text: RopeSlice,
    syntax: Option<&Syntax>,
    pos: usize,
) -> Option<usize> {
    matching_bracket_within(text, syntax, pos, SEARCH_LIMIT)
}

/// [`matching_bracket`], looking at up to `limit` characters where the grammar does not tell.
pub(super) fn matching_bracket_within(
    text: RopeSlice,
    syntax: Option<&Syntax>,
    pos: usize,
    limit: usize,
) -> Option<usize> {
    let pair = bracket_pair(text.get_char(pos)?)?;
    let Some((syntax, node)) =
        syntax.and_then(|syntax| Some((syntax, node_at(text, syntax, pos)?)))
    else {
        return count_through_text(text, pair, pos, limit);
    };
    if is_token(&node) {
        if let Some(found) = pair_among_siblings(text, &node, pair, pos) {
            return Some(found);
        }
        if pair.0 == '<' {
            return None;
        }
    }
    let found = count_through_text(text, pair, pos, limit)?;
    let other = node_at(text, syntax, found)?;
    let alike = if is_token(&node) { is_token(&other) } else { node.kind_id() == other.kind_id() };
    alike.then_some(found)
}

fn node_at<'a>(text: RopeSlice, syntax: &'a Syntax, pos: usize) -> Option<Node<'a>> {
    let start = text.char_to_byte(pos);
    let node = syntax.node_in_layer_at_start(start..start + text.char(pos).len_utf8())?;
    // A token alone in its node, as each is among a comment's words, is that node's text.
    let alone = |parent: &Node<'_>| {
        is_token(&node) && parent.child_count() == 1 && parent.kind() != "ERROR"
    };
    Some(node.parent().filter(alone).unwrap_or(node))
}

/// Whether `node` is spelled out in the grammar, as punctuation is and a string's text is not.
fn is_token(node: &Node<'_>) -> bool {
    !node.is_named() && node.child_count() == 0
}

/// The match for the bracket at `pos`, in the token `node`, among the tokens beside it.
fn pair_among_siblings(
    text: RopeSlice,
    node: &Node<'_>,
    (open, close): (char, char),
    pos: usize,
) -> Option<usize> {
    let parent = node.parent()?;
    let mut opened = Vec::new();
    // The first and last tokens of a node pair without a look at all that is between them.
    if let Some((first, last)) = outer_tokens(text, &parent)
        && (text.char(first), text.char(last)) == (open, close)
        && (pos == first || pos == last)
    {
        return Some(if pos == first { last } else { first });
    }
    for token in parent.children().take(SEARCH_LIMIT).filter(is_token) {
        let start = text.try_byte_to_char(token.start_byte() as usize).ok()?;
        let end = text.try_byte_to_char(token.end_byte() as usize).ok()?;
        for (at, ch) in (start..end).zip(text.chars_at(start)) {
            if ch == open {
                opened.push(at);
            } else if ch == close {
                let opener = opened.pop();
                if at == pos {
                    return opener;
                }
                if opener == Some(pos) {
                    return Some(at);
                }
            }
        }
    }
    None
}

/// Where the one-character tokens that start and end `node` are, in a node with more children than
/// a search looks at. In one with fewer, `(a)(b)` may start and end with brackets of two pairs.
fn outer_tokens(text: RopeSlice, node: &Node<'_>) -> Option<(usize, usize)> {
    let count = node.child_count();
    if (count as usize) <= SEARCH_LIMIT {
        return None;
    }
    let at = |i: u32| {
        let token = node.child(i).filter(is_token)?;
        let start = text.try_byte_to_char(token.start_byte() as usize).ok()?;
        (text.get_char(start)?.len_utf8() as u32 == token.end_byte() - token.start_byte())
            .then_some(start)
    };
    Some((at(0)?, at(count - 1)?))
}

/// The match for the bracket at `pos`, counting nesting depth through the text.
fn count_through_text(
    text: RopeSlice,
    (open, close): (char, char),
    pos: usize,
    limit: usize,
) -> Option<usize> {
    let bracket = text.get_char(pos)?;
    let forward = bracket == open;
    let other = if forward { close } else { open };
    let mut chars = text.chars_at(if forward { pos + 1 } else { pos });
    let mut depth = 1usize;
    for i in 0..limit {
        let candidate = if forward { chars.next() } else { chars.prev() }?;
        if candidate == bracket {
            depth += 1;
        } else if candidate == other {
            depth -= 1;
            if depth == 0 {
                return Some(if forward { pos + i + 1 } else { pos - i - 1 });
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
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
}
