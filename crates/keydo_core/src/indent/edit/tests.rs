//! Partly ported from Helix's `helix-term/tests/test/commands/insert.rs` and `commands.rs`, with
//! insert mode's cursors as points, written `|`.

use std::sync::LazyLock;

use ropey::Rope;
use smallvec::SmallVec;

use super::*;
use crate::buffer::core::Buffer;
use crate::catalog::Entry;
use crate::config::EditorConfig;
use crate::indent::IndentWidth;
use crate::indent::Indentation;
use crate::indent::TabWidth;
use crate::indent::skip_without_grammar;
use crate::line_ending::LineEnding;
use crate::syntax::LanguageRegistry;
use crate::syntax::config::LanguageConfig;
use crate::test::plain;
use crate::test::print;

static LANGUAGES: LazyLock<LanguageRegistry> = LazyLock::new(|| {
    LanguageRegistry::new(LanguageConfig::bundled()).expect("the bundled languages load")
});

/// `text` without the `|`s, and a cursor where each was, the first primary.
fn cursors(text: &str) -> (String, Selection) {
    let mut plain = String::new();
    let mut ranges: SmallVec<[Range; 1]> = SmallVec::new();
    for ch in text.chars() {
        if ch == '|' {
            ranges.push(Range::point(plain.chars().count()));
        } else {
            plain.push(ch);
        }
    }
    assert!(!ranges.is_empty(), "{text:?} has no cursor");
    (plain, Selection::new(ranges, 0))
}

/// `rope` with a `|` at each range's head.
fn show(rope: &Rope, selection: &Selection) -> String {
    let mut text = rope.to_string();
    let mut heads: Vec<usize> = selection.iter().map(|range| range.head).collect();
    heads.sort_unstable();
    for head in heads.into_iter().rev() {
        text.insert(rope.char_to_byte(head), '|');
    }
    text
}

/// A buffer of `text` in `language`, or `None`, after saying so, when its grammar isn't built.
fn buffer(language: Option<&str>, text: &str) -> Option<Buffer> {
    let builder = Buffer::builder().from_rope("edit", Rope::from(text));
    let Some(language) = language else {
        return Some(builder.build().expect("a memory buffer builds"));
    };
    let id = LANGUAGES.language_for_name(language).expect("a built-in language");
    let buffer =
        builder.with_language(id).with_languages(&LANGUAGES).build().expect("a buffer builds");
    if buffer.language().and_then(|state| state.syntax.as_ref()).is_none() {
        skip_without_grammar(language);
        return None;
    }
    Some(buffer)
}

/// What `edit` does to `before`'s text and selection in `language` under `editor`.
fn edited_with(
    editor: &EditorConfig,
    language: Option<&str>,
    before: (String, Selection),
    edit: impl FnOnce(&IndentContext, &Selection) -> Option<Transaction>,
) -> Option<(Rope, Selection)> {
    let (text, selection) = before;
    let buffer = buffer(language, &text)?;
    let context = IndentContext::new(&buffer, &LANGUAGES, editor);
    let mut rope = buffer.rope().clone();
    let Some(txn) = edit(&context, &selection) else { return Some((rope, selection)) };
    assert!(txn.apply(&mut rope), "the edit fits");
    let after = txn.selection().cloned().unwrap_or_else(|| selection.map(txn.changes()));
    Some((rope, after))
}

/// Checks that `edit` turns `before` into `after`, cursors written `|`; skipped without the
/// language's grammar.
fn check(
    language: Option<&str>,
    before: &str,
    after: &str,
    edit: impl FnOnce(&IndentContext, &Selection) -> Option<Transaction>,
) {
    check_with(&EditorConfig::default(), language, before, after, edit);
}

fn check_with(
    editor: &EditorConfig,
    language: Option<&str>,
    before: &str,
    after: &str,
    edit: impl FnOnce(&IndentContext, &Selection) -> Option<Transaction>,
) {
    if let Some((rope, selection)) = edited_with(editor, language, cursors(before), edit) {
        assert_eq!(show(&rope, &selection), after, "from {before:?}");
    }
}

fn enter(context: &IndentContext, selection: &Selection) -> Option<Transaction> {
    Some(context.insert_newline(selection, false))
}

fn open_below(context: &IndentContext, selection: &Selection) -> Option<Transaction> {
    Some(context.open_lines(selection, Open::Below, 1, true))
}

fn open_above(context: &IndentContext, selection: &Selection) -> Option<Transaction> {
    Some(context.open_lines(selection, Open::Above, 1, true))
}

#[test]
fn insert_newline_many_selections() {
    check(None, "|one\n|two\n|three\n", "\n|one\n\n|two\n\n|three\n", enter);
    check(
        None,
        "|🏴‍☠️          |🏴‍☠️          |🏴‍☠️\n|🏴‍☠️          |🏴‍☠️          |🏴‍☠️\n",
        "\n|🏴‍☠️\n|🏴‍☠️\n|🏴‍☠️\n\n|🏴‍☠️\n|🏴‍☠️\n|🏴‍☠️\n",
        enter,
    );
    check(
        None,
        "id |1,Item |1,cost |1,location |1\nid |1|0,Item |1|0",
        "id\n|1,Item\n|1,cost\n|1,location\n|1\nid\n|1\n|0,Item\n|1\n|0",
        enter,
    );
    check(
        None,
        "real R〉 |¦ 〈real R〉 @ 〈real R〉\n|¦ 〈real R〉 + 〈ureal R〉 i |¦ 〈real R〉 - 〈ureal R〉 i",
        "real R〉\n|¦ 〈real R〉 @ 〈real R〉\n\n|¦ 〈real R〉 + 〈ureal R〉 i\n|¦ 〈real R〉 - 〈ureal R〉 i",
        enter,
    );
}

#[test]
fn insert_newline_trims_trailing_whitespace() {
    check(None, "hello       |\nworld\n", "hello\n|\nworld\n", enter);
    check(None, "hello        |world\n", "hello\n|world\n", enter);
    check(None, "hello        |     world\n", "hello\n|     world\n", enter);
}

#[test]
fn insert_newline_trims_whitespace_only_back_to_the_previous_cursor() {
    check(None, "\"| | |\"", "\"\n|\n|\n|\"", enter);
}

#[test]
fn insert_newline_indents_the_new_line() {
    check(Some("rust"), "fn a() {|\n}\n", "fn a() {\n    |\n}\n", enter);
    check(Some("rust"), "fn a() {\n    b();|\n}\n", "fn a() {\n    b();\n    |\n}\n", enter);
}

#[test]
fn insert_newline_between_a_pair_puts_the_close_on_its_own_line() {
    check(Some("rust"), "fn a() {|}\n", "fn a() {\n    |\n}\n", enter);
    check(
        Some("rust"),
        "fn a() {\n    b(|);\n}\n",
        "fn a() {\n    b(\n        |\n    );\n}\n",
        enter,
    );
    check(None, "x = \"|\"\n", "x = \"\n    |\n\"\n", enter);
}

#[test]
fn insert_newline_over_a_selection_to_replace_replaces_it() {
    let before = print("fn a() {\n    b(#[arg|]#);\n}\n");
    let replaced = edited_with(&EditorConfig::default(), Some("rust"), before, |context, sel| {
        Some(context.insert_newline(sel, true))
    });
    if let Some((rope, selection)) = replaced {
        assert_eq!(show(&rope, &selection), "fn a() {\n    b(\n        |\n    );\n}\n");
    }
}

#[test]
fn insert_newline_over_adjacent_blank_selections_replaces_each() {
    let before = print("#[  |]##(  |)#x\n");
    let replaced = edited_with(&EditorConfig::default(), None, before, |context, sel| {
        Some(context.insert_newline(sel, true))
    });
    let (rope, selection) = replaced.expect("a plain buffer");
    assert_eq!(show(&rope, &selection), "\n|\n|x\n");
}

#[test]
fn insert_newline_continues_a_line_comment() {
    check(Some("rust"), "// Hello world!|\n", "// Hello world!\n// |\n", enter);
    check(Some("rust"), "|// Hello world!\n", "\n|// Hello world!\n", enter);
    check(Some("rust"), "// Hello world!\n// |\n", "// Hello world!\n//\n// |\n", enter);
    check(Some("rust"), "// hello    | world\n", "// hello\n// | world\n", enter);
    check(
        Some("rust"),
        "    /// Docs|\n    fn a() {}\n",
        "    /// Docs\n    /// |\n    fn a() {}\n",
        enter,
    );
}

#[test]
fn insert_newline_continues_comments_at_many_cursors() {
    let before = "/// Docs| \npub struct A;\n\n/// Docs| \npub struct B;\n";
    let Some(once) = edited_with(&EditorConfig::default(), Some("rust"), cursors(before), enter)
    else {
        return;
    };
    let again = show(&once.0, &once.1);
    check(
        Some("rust"),
        &again,
        "/// Docs\n///\n/// | \npub struct A;\n\n/// Docs\n///\n/// | \npub struct B;\n",
        enter,
    );
}

#[test]
fn insert_newline_continues_only_comments() {
    check(Some("python"), "#!/usr/bin/env python|\n", "#!/usr/bin/env python\n|\n", enter);
    check(
        Some("python"),
        "s = \"\"\"\n# Title|\n\"\"\"\n",
        "s = \"\"\"\n# Title\n|\n\"\"\"\n",
        enter,
    );
    let off = EditorConfig { continue_comments: false, ..EditorConfig::default() };
    check_with(&off, Some("rust"), "// Hello|\n", "// Hello\n|\n", enter);
}

#[test]
fn insert_newline_uses_the_buffers_line_ending() {
    let Some(buffer) = buffer(None, "a\r\nb\r\n") else { return };
    assert_eq!(buffer.line_ending(), LineEnding::Crlf);
    let context = IndentContext::new(&buffer, &LANGUAGES, &EditorConfig::default());
    let mut rope = buffer.rope().clone();
    assert!(context.insert_newline(&Selection::point(1), false).apply(&mut rope));
    assert_eq!(rope.to_string(), "a\r\n\r\nb\r\n");
}

fn tab(context: &IndentContext, selection: &Selection) -> Option<Transaction> {
    Some(context.insert_tab(selection, 1))
}

#[test]
fn insert_tab_reaches_the_next_level() {
    check(
        None,
        "SELECT |*\nFROM |table\nWHERE |condition\n",
        "SELECT  |*\nFROM    |table\nWHERE   |condition\n",
        tab,
    );
    let tabs = buffer(None, "\ta\n\tb\n").expect("a plain buffer");
    let context = IndentContext::new(&tabs, &LANGUAGES, &EditorConfig::default());
    let mut rope = tabs.rope().clone();
    assert!(context.insert_tab(&Selection::point(2), 1).apply(&mut rope));
    assert_eq!(rope.to_string(), "\ta\t\n\tb\n");
}

fn backspace(context: &IndentContext, selection: &Selection) -> Option<Transaction> {
    context.delete_char_backward(selection)
}

#[test]
fn delete_char_backward_deletes_back_to_the_previous_indent_stop() {
    // The first two lines make the buffer indent by four spaces.
    let four = |line: &str| format!("a\n    b\n{line}");
    check(None, &four("        |x\n"), &four("    |x\n"), backspace);
    check(None, &four("      |x\n"), &four("    |x\n"), backspace);
    check(None, &four("    |x\n"), &four("|x\n"), backspace);
    check(None, &four("\t\t|x\n"), &four("\t|x\n"), backspace);
    check(None, &four("  \t  |x\n"), &four("  \t|x\n"), backspace);
    check(None, &four("a    |x\n"), &four("a   |x\n"), backspace);
    check(None, "|x\n", "|x\n", backspace);
}

#[test]
fn delete_char_backward_merges_overlapping_deletions() {
    check(None, " | |a |axxx|a", "|a|axx|a", backspace);
}

#[test]
fn open_above_in_plain_text() {
    check(None, "Helix |is cool", "|\nHelix is cool", open_above);
    check(
        None,
        "  This line has 2 spaces in front of it|\n",
        "  |\n  This line has 2 spaces in front of it\n",
        open_above,
    );
    check(None, "I use\nb|tw.\n", "I use\n|\nbtw.\n", open_above);
    check(None, "I use\n    b|tw.\n", "I use\n    |\n    btw.\n", open_above);
}

#[test]
fn open_with_multiple_cursors() {
    check(None, "|Helix\n|is\n|cool", "|\nHelix\n|\nis\n|\ncool", open_above);
    check(
        None,
        "    |Helix\n    |is\n    |cool",
        "    |\n    Helix\n    |\n    is\n    |\n    cool",
        open_above,
    );
    check(None, "|Helix\n|is\n|cool", "Helix\n|\nis\n|\ncool\n|", open_below);
    check(
        None,
        "    |Helix\n    |is\n    |cool",
        "    Helix\n    |\n    is\n    |\n    cool\n    |",
        open_below,
    );
}

#[test]
fn open_continues_a_comment_only_from_a_comment() {
    check(
        Some("rust"),
        "fn main() {\n    // |VIP comment\n    l|et yes = false;\n}",
        "fn main() {\n    // |\n    // VIP comment\n    |\n    let yes = false;\n}",
        open_above,
    );
    check(
        Some("rust"),
        "fn main() {\n    // |VIP comment\n    l|et yes = false;\n}",
        "fn main() {\n    // VIP comment\n    // |\n    let yes = false;\n    |\n}",
        open_below,
    );
}

#[test]
fn open_above_with_comments() {
    check(Some("rust"), "// a commen|t", "// |\n// a comment", open_above);
    check(Some("rust"), "    // a comm|ent", "    // |\n    // a comment", open_above);
    check(
        Some("rust"),
        "fn main() { }\n// yeetus deletus|\n",
        "fn main() { }\n// |\n// yeetus deletus\n",
        open_above,
    );
    check(
        Some("rust"),
        "fn main() { }\n    // yeetus deletus|\n",
        "fn main() { }\n    // |\n    // yeetus deletus\n",
        open_above,
    );
}

#[test]
fn open_below_indents_by_the_tree() {
    check(Some("rust"), "fn a() {|\n}\n", "fn a() {\n    |\n}\n", open_below);
    check(Some("rust"), "fn a() {\n|}\n", "fn a() {\n    |\n}\n", open_above);
    check(
        Some("python"),
        "def f():\n    |y = 1\nz = 2\n",
        "def f():\n    y = 1\n    |\nz = 2\n",
        open_below,
    );
    check(Some("python"), "def f():\n    |y = 1", "def f():\n    y = 1\n    |", open_below);
    check(Some("python"), "def f():\n    |return 1", "def f():\n    return 1\n|", open_below);
}

#[test]
fn open_with_a_count_opens_that_many_lines() {
    check(None, "  |a\nb\n", "  a\n  |\n  |\n  |\nb\n", |context, selection| {
        Some(context.open_lines(selection, Open::Below, 3, true))
    });
}

#[test]
fn open_without_continuing_comments_only_indents() {
    check(
        Some("rust"),
        "fn a() {\n    // a| comment\n}\n",
        "fn a() {\n    |\n    // a comment\n}\n",
        |context, sel| Some(context.open_lines(sel, Open::Above, 1, false)),
    );
}

const INSERT_WITH_INDENT: &str = concat!(
    "|fn foo() {\n",
    "|    if let Some(_) = None {\n",
    "|\n",
    "|    }\n",
    "| \n",
    "|}\n",
    "|\n",
    "|fn bar() {\n",
    "|\n",
    "|}\n",
);

#[test]
fn insert_at_line_start_indents_an_empty_line() {
    let after = concat!(
        "|fn foo() {\n",
        "    |if let Some(_) = None {\n",
        "        |\n",
        "    |}\n",
        "| \n",
        "|}\n",
        "|\n",
        "|fn bar() {\n",
        "    |\n",
        "|}\n",
    );
    check(Some("rust"), INSERT_WITH_INDENT, after, |context, selection| {
        Some(context.insert_with_indent(selection, LineEdge::Start))
    });
}

#[test]
fn insert_at_line_end_indents_an_empty_line() {
    let after = concat!(
        "fn foo() {|\n",
        "    if let Some(_) = None {|\n",
        "        |\n",
        "    }|\n",
        " |\n",
        "}|\n",
        "|\n",
        "fn bar() {|\n",
        "    |\n",
        "}|\n",
    );
    check(Some("rust"), INSERT_WITH_INDENT, after, |context, selection| {
        Some(context.insert_with_indent(selection, LineEdge::End))
    });
}

fn join(text: &str, count: usize, select_space: bool, language: Option<&str>) -> Option<String> {
    let (rope, selection) =
        edited_with(&EditorConfig::default(), language, print(text), |context, selection| {
            context.join_lines(selection, count, select_space)
        })?;
    Some(plain(rope.clone(), &selection.min_width_1(rope.slice(..))))
}

#[test]
fn join_selections() {
    assert_eq!(join("#[a|]#bc\ndef\n", 1, false, None).unwrap(), "#[a|]#bc def\n");
    assert_eq!(join("#[a|]#bc\n\ndef\n", 2, false, None).unwrap(), "#[a|]#bc def\n");
    assert_eq!(join("#[a|]#bc\n\n    def\n", 2, false, None).unwrap(), "#[a|]#bc def\n");
    assert_eq!(join("#[a|]#bc\ndef\nghi\n", 2, false, None).unwrap(), "#[a|]#bc def ghi\n");
    assert_eq!(join("#[a|]#bc\n", 1, false, None).unwrap(), "#[a|]#bc\n", "nothing below");
}

#[test]
fn join_selections_space() {
    assert_eq!(
        join("#[a\n\nb\n\nc\n\nd\n\ne|]#\n", 1, true, None).unwrap(),
        "a#[ |]#b#( |)#c#( |)#d#( |)#e\n"
    );
    assert_eq!(join("#[a|]#bc\ndef\n", 1, true, None).unwrap(), "abc#[ |]#def\n");
    assert_eq!(join("#[a|]#bc\n\ndef\n", 1, true, None).unwrap(), "#[a|]#bc\ndef\n");
    assert_eq!(
        join("#[aaa   \n\nbb  \n\nc |]#\n", 1, true, None).unwrap(),
        "aaa   #[ |]#bb  #( |)#c \n"
    );
}

#[test]
fn join_selections_comment() {
    let Some(joined) = join("/// #[a|]#bc\n/// def\n", 1, false, Some("rust")) else { return };
    assert_eq!(joined, "/// #[a|]#bc def\n");
    assert_eq!(
        join("#[| // a\n// b\n/// c\n/// d\ne\n/// f\n// g]#\n", 1, false, Some("rust")).unwrap(),
        "#[| // a b /// c d e f // g]#\n",
        "a comment token is only dropped where it repeats the line above's"
    );
    assert_eq!(
        join("#[|\t// Join comments\n\t// with indent]#", 1, false, Some("rust")).unwrap(),
        "#[|\t// Join comments with indent]#"
    );
}

#[test]
fn joining_from_cursors_on_adjacent_lines_joins_each_break_once() {
    // From line 0 the `//` on line 2 repeats line 0's; from line 1 it starts a comment.
    let joined = edited_with(
        &EditorConfig::default(),
        Some("rust"),
        print("#[|/]#/ a\n#(|b)#\n// c\nd\n"),
        |context, selection| context.join_lines(selection, 2, false),
    );
    let Some((rope, _)) = joined else { return };
    assert_eq!(rope.to_string(), "// a b c d\n");
}

#[test]
fn enter_in_a_code_block_indents_by_the_blocks_language() {
    check(
        Some("markdown"),
        "# Code\n\n```rust\nfn a() {|}\n```\n",
        "# Code\n\n```rust\nfn a() {\n  |\n}\n```\n",
        enter,
    );
}

/// What `edit` does to `before`, cursors written `|`, in a plain buffer indenting with `style`.
fn in_style(
    style: IndentStyle,
    editor: &EditorConfig,
    before: &str,
    edit: impl FnOnce(&IndentContext, &Selection) -> Option<Transaction>,
) -> String {
    let (text, selection) = cursors(before);
    let mut buffer = buffer(None, &text).expect("a plain buffer");
    buffer.set_indent_override(Some(style));
    let context = IndentContext::new(&buffer, &LANGUAGES, editor);
    let mut rope = buffer.rope().clone();
    let Some(txn) = edit(&context, &selection) else { return show(&rope, &selection) };
    assert!(txn.apply(&mut rope), "the edit fits");
    let after = txn.selection().cloned().unwrap_or_else(|| selection.map(txn.changes()));
    show(&rope, &after)
}

#[test]
fn insert_tab_counts_display_columns() {
    let four = IndentStyle::spaces(4);
    let spaces = Indentation::spaces(IndentWidth::new(4).expect("1 to 16"));
    let mut editor = EditorConfig { indentation: spaces, ..EditorConfig::default() };
    assert_eq!(in_style(four, &editor, "\t|x\n", tab), "\t    |x\n");
    assert_eq!(in_style(four, &editor, "日本|x\n", tab), "日本    |x\n");
    editor.indentation = editor.indentation.with_tab_width(TabWidth::new(3).expect("1 to 16"));
    assert_eq!(in_style(four, &editor, "\t|x\n", tab), "\t |x\n");
}

#[test]
fn enter_without_an_indent_query_keeps_the_width_of_the_line_above() {
    let editor = EditorConfig::default();
    assert_eq!(
        in_style(IndentStyle::spaces(4), &editor, "      foo|", enter),
        "      foo\n      |"
    );
    assert_eq!(in_style(IndentStyle::Tabs, &editor, "\t  foo|", enter), "\t  foo\n\t  |");
}

#[test]
fn enter_from_two_cursors_in_one_lines_indentation_moves_it_down_once() {
    check(None, "  |  |x\n", "\n  |  |x\n", enter);
}

#[test]
fn enter_between_a_pair_leaves_a_point_cursor() {
    check(None, "a(|)\nb(|)\n", "a(\n    |\n)\nb(\n    |\n)\n", enter);
    let Some((_, selection)) =
        edited_with(&EditorConfig::default(), None, cursors("a(|)\n"), enter)
    else {
        return;
    };
    assert!(selection.iter().all(|range| range.anchor == range.head), "{selection:?}");
}

#[test]
fn enter_keeps_a_forward_ranges_anchor_before_its_cursor() {
    let ranges = |text: &str, anchor: usize, head: usize| {
        let before = (text.to_string(), Selection::single(anchor, head));
        let (_, after) =
            edited_with(&EditorConfig::default(), None, before, enter).expect("plain text");
        (after.primary().anchor, after.primary().head)
    };
    assert_eq!(ranges("ab\n", 1, 2), (2, 3));
    assert_eq!(ranges("a()\n", 2, 3), (7, 8));
    assert_eq!(ranges("ab  cd\n", 4, 5), (3, 4));
    assert_eq!(ranges("  x\n", 0, 3), (1, 4));
}

#[test]
fn enter_keeps_a_backward_ranges_anchor_on_its_char() {
    let Some(buffer) = buffer(Some("rust"), "fn a() { f(); }\n") else { return };
    let context = IndentContext::new(&buffer, &LANGUAGES, &EditorConfig::default());
    let mut rope = buffer.rope().clone();
    let txn = context.insert_newline(&Selection::single(12, 11), false);
    assert!(txn.apply(&mut rope));
    let range = txn.selection().expect("a selection").primary();
    assert_eq!(rope.char(range.anchor - 1), ')', "in {rope:?}");
    assert_eq!(rope.to_string(), "fn a() { f(\n    \n); }\n");
}

#[test]
fn joining_onto_a_last_line_of_blanks_drops_them() {
    assert_eq!(join("#[a|]#\n   ", 1, false, None).unwrap(), "#[a|]#");
    let Some(joined) = join("// #[a|]#\n// ", 1, false, Some("rust")) else { return };
    assert_eq!(joined, "// #[a|]#");
}

#[test]
fn joining_in_a_code_block_drops_the_blocks_comment_token() {
    let Some(joined) = join("```rust\n#[// a|]#\n// b\n```\n", 1, false, Some("markdown")) else {
        return;
    };
    assert_eq!(joined, "```rust\n#[// a|]# b\n```\n");
}

#[test]
fn opening_a_line_in_a_block_quote_continues_it() {
    check(Some("markdown"), "> > a|\nb\n", "> > a\n> > |\nb\n", open_below);
    check(Some("markdown"), "x\n> a|\n", "x\n> |\n> a\n", open_above);
}

#[test]
fn a_block_quote_is_not_continued_with_continue_comments_off() {
    let editor = EditorConfig { continue_comments: false, ..EditorConfig::default() };
    check_with(&editor, Some("markdown"), "> a|\n", "> a\n|\n", enter);
}

#[test]
fn quote_markers_keep_their_indentation_and_tabs() {
    check(Some("markdown"), "  >\t> a|\n", "  >\t> a\n  >\t> |\n", enter);
    check(Some("markdown"), ">|\n", ">\n> |\n", enter);
}
