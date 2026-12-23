use std::sync::LazyLock;

use ropey::Rope;

use super::*;
use crate::buffer::core::Buffer;
use crate::catalog::Entry;
use crate::config::EditorConfig;
use crate::indent::skip_without_grammar;
use crate::syntax::LanguageRegistry;
use crate::test::plain;
use crate::test::print;

static LANGUAGES: LazyLock<LanguageRegistry> = LazyLock::new(|| {
    LanguageRegistry::new(LanguageConfig::bundled()).expect("the bundled languages load")
});

fn buffer(language: &str, text: &str) -> Buffer {
    let id = LANGUAGES.language_for_name(language).expect("a built-in language");
    let builder = Buffer::builder().from_rope("comment", Rope::from(text));
    builder.with_language(id).with_languages(&LANGUAGES).build().expect("a buffer builds")
}

fn toggled(buffer: &Buffer, selection: &Selection, style: CommentStyle) -> String {
    let context = IndentContext::new(buffer, &LANGUAGES, &EditorConfig::default());
    let txn = context.toggle_comments(selection, style).expect("comment tokens");
    let mut rope = buffer.rope().clone();
    assert!(txn.apply(&mut rope));
    plain(rope, txn.selection().unwrap_or(selection))
}

#[track_caller]
fn check(language: &str, style: CommentStyle, before: &str, after: &str) {
    let (text, selection) = print(before);
    assert_eq!(toggled(&buffer(language, &text), &selection, style), after, "{before}");
}

/// Toggles `before` to `after` and back.
#[track_caller]
fn check_both(language: &str, style: CommentStyle, before: &str, after: &str) {
    check(language, style, before, after);
    check(language, style, after, before);
}

use CommentStyle::Block;
use CommentStyle::Either;
use CommentStyle::Line;

#[test]
fn a_line_is_commented_and_uncommented_under_its_cursor() {
    for style in [Either, Line] {
        check_both("rust", style, "  l#[e|]#t a;\n", "  // l#[e|]#t a;\n");
        check_both("rust", style, "#[l|]#et a;", "// #[l|]#et a;");
    }
}

#[test]
fn tokens_line_up_and_blank_lines_stay_blank() {
    let before = "#[  if a {\n\n    b\n  }\n|]#c\n";
    check_both("rust", Either, before, "#[  // if a {\n\n  //   b\n  // }\n|]#c\n");
}

#[test]
fn lines_are_commented_again_when_one_of_them_is_not() {
    check_both("rust", Either, "#[// a\nb|]#\n", "#[// // a\n// b|]#\n");
}

#[test]
fn any_of_the_languages_tokens_is_taken_out() {
    check("rust", Either, "#[/// a\n// b|]#\n", "#[a\nb|]#\n");
}

#[test]
fn the_space_after_tokens_stays_when_a_line_lacks_it() {
    check("rust", Either, "#[// a\n//b|]#\n", "#[ a\nb|]#\n");
    check("rust", Either, "#[// a\n//\n// b|]#\n", "#[a\n\nb|]#\n");
}

#[test]
fn cursors_on_neighboring_lines_are_one_group_and_others_line_up_apart() {
    check_both("rust", Either, "  #[a|]#\n    #(b|)#\n", "  // #[a|]#\n  //   #(b|)#\n");
    check_both("rust", Either, "  #[a|]#\n\n    #(b|)#\n", "  // #[a|]#\n\n    // #(b|)#\n");
}

#[test]
fn a_language_with_only_block_comments_wraps_each_line() {
    for style in [Either, Line] {
        check_both("css", style, "  c#[o|]#lor: red;\n", "  /* c#[o|]#lor: red; */\n");
        check_both("css", style, "#[a\n\n  b\n|]#", "#[/* a */\n\n  /* b */\n|]#");
        check("css", style, "#[/* a */\nb|]#", "#[/* a */\n/* b */|]#");
    }
}

#[test]
fn a_block_comment_goes_around_the_selection_which_takes_it_in() {
    check_both("rust", Block, "a #[b|]# #(cd|)# e", "/* a #[b|]# #(cd|)# e */");
    check_both("rust", Block, "a(#[bc|]#, #(|de)#)", "a(#[/* bc */|]#, #(|/* de */)#)");
    check_both("rust", Block, "#[ab\n  cd|]#\n", "#[/* ab\n  cd */|]#\n");
}

#[test]
fn selections_that_touch_are_commented_apart() {
    let buffer = buffer("rust", "bcde");
    let context = IndentContext::new(&buffer, &LANGUAGES, &EditorConfig::default());
    let ranges = [Range::new(0, 2), Range::new(2, 4)];
    let selection = Selection::new(ranges.into_iter().collect(), 0);
    let txn = context.toggle_comments(&selection, Block).expect("comment tokens");
    let mut rope = buffer.rope().clone();
    assert!(txn.apply(&mut rope));
    assert_eq!(rope, "/* bc *//* de */");
    let selected = txn.selection().expect("a selection").ranges();
    assert_eq!(selected, [Range::new(0, 8), Range::new(8, 16)]);
}

#[test]
fn a_bare_cursor_puts_a_block_comment_around_its_line() {
    check_both("rust", Block, "  l#[e|]#t a;\n", "  /* l#[e|]#t a; */\n");
}

#[test]
fn block_comments_are_taken_out_by_the_toggle_for_either() {
    check("rust", Either, "/* #[a|]# */", "#[a|]#");
    check("rust", Either, "#[/* a\n b */|]#", "#[a\n b|]#");
    check("rust", Line, "/* #[a|]# */", "// /* #[a|]# */");
    check("lua", Either, "--[[ #[a|]# --]]", "#[a|]#");
}

#[test]
fn two_comments_are_not_one() {
    check("rust", Block, "#[/* a */ b /* c */|]#", "#[/* /* a */ b /* c */ */|]#");
    check("rust", Block, "#[/* a /* b */ c */|]#", "#[a /* b */ c|]#");
}

#[test]
fn empty_comments_are_taken_out() {
    check("rust", Either, "#[//|]#", "#[|]#");
    check("rust", Block, "#[/**/|]#", "#[|]#");
    check("rust", Block, "#[/* */|]#", "#[|]#");
}

#[test]
fn a_language_without_block_comments_uses_line_comments() {
    check_both("bash", Block, "a #[bc|]#\n", "# a #[bc|]#\n");
}

#[test]
fn line_endings_and_wide_characters_are_kept() {
    check_both("rust", Either, "#[字\r\nb\r\n|]#", "#[// 字\r\n// b\r\n|]#");
    check_both("css", Either, "#[字\r\nb\r\n|]#", "#[/* 字 */\r\n/* b */\r\n|]#");
}

#[test]
fn a_blank_line_is_left_alone_and_a_language_without_tokens_reported() {
    check("rust", Either, "#[ |]# \n", "#[ |]# \n");

    let json = buffer("json", "{}");
    let context = IndentContext::new(&json, &LANGUAGES, &EditorConfig::default());
    assert_eq!(context.toggle_comments(&Selection::single(0, 1), Either), Err(NoCommentTokens));
}

/// Whether every one of `languages` has its grammar built.
fn built(languages: &[&str]) -> bool {
    languages.iter().all(|language| {
        let built = buffer(language, "a").syntax().is_some();
        if !built {
            skip_without_grammar(language);
        }
        built
    })
}

#[test]
fn a_line_that_opens_a_block_comment_has_no_line_comment() {
    check("lua", Either, "#[--[[ a --]]\n-- b|]#", "#[-- --[[ a --]]\n-- -- b|]#");
    check_both("lua", Line, "--[[ #[a|]# --]]", "-- --[[ #[a|]# --]]");
    check("lua", Either, "--[[ #[a|]# ]]", "#[a|]#");
    check("nim", Line, "#[#[ a ]#|]#", "#[# #[ a ]#|]#");
}

#[test]
fn a_token_that_is_a_word_does_not_match_part_of_one() {
    check_both("batch", Either, "#[R|]#EMOTE=1", "REM #[R|]#EMOTE=1");
}

#[test]
fn a_cursor_on_a_character_partly_taken_out_stays_in_the_text() {
    let text = "// \u{301}";
    let selection = Selection::single(2, 4);
    let buffer = buffer("rust", text);
    let context = IndentContext::new(&buffer, &LANGUAGES, &EditorConfig::default());
    let txn = context.toggle_comments(&selection, Either).expect("comment tokens");
    let mut rope = buffer.rope().clone();
    assert!(txn.apply(&mut rope));
    assert!(txn.selection().expect("a selection").primary().to() <= rope.len_chars(), "{rope:?}");
}

/// Toggles the line `at` starts, and back.
#[track_caller]
fn check_line(language: &str, text: &str, at: &str, commented: &str) {
    let cursor = Selection::point(text[..text.find(at).expect("in the text")].chars().count());
    let toggle = |text: &str, selection: &Selection| {
        let buffer = buffer(language, text);
        let context = IndentContext::new(&buffer, &LANGUAGES, &EditorConfig::default());
        let txn = context.toggle_comments(selection, Either).expect("comment tokens");
        let mut rope = buffer.rope().clone();
        assert!(txn.apply(&mut rope));
        (rope.to_string(), txn.selection().expect("a selection").clone())
    };
    let (once, selection) = toggle(text, &cursor);
    assert_eq!(once, text.replacen(at, commented, 1));
    assert_eq!(toggle(&once, &selection).0, text, "from {once:?}");
}

#[test]
fn the_end_of_embedded_code_is_toggled_back() {
    if built(&["html", "javascript", "css"]) {
        let html = "<style>\na { b: c }\n</style>\n<script>\nlet a;\n</script>\n";
        check_line("html", html, "</style>", "<!-- </style> -->");
        check_line("html", html, "</script>", "<!-- </script> -->");
    }
    if built(&["markdown", "markdown.inline", "rust"]) {
        check_line("markdown", "```rust\nlet a;\n```\n\nb\n", "```\n\n", "<!-- ``` -->\n\n");
    }
}

#[test]
fn code_embedded_in_part_of_a_line_does_not_decide_its_comment() {
    if built(&["markdown", "markdown.inline", "latex"]) {
        check_line("markdown", "$x$ is a\n", "$x$ is a", "<!-- $x$ is a -->");
    }
}

#[test]
fn an_html_macro_is_commented_as_rust() {
    if built(&["rust", "html"]) {
        let rust = "fn a() {\n    html! {\n        p { \"x\" }\n    }\n}\n";
        check_line("rust", rust, "p { \"x\" }", "// p { \"x\" }");
    }
}

#[test]
fn embedded_code_is_commented_in_its_own_language() {
    if !built(&["html", "javascript", "css"]) {
        return;
    }
    let html = "<style>\na { b: c }\n</style>\n<script>\nlet a;\n</script>\n<p>a</p>\n";
    for (line, commented) in [
        ("<style>", "<!-- <style> -->"),
        ("a { b: c }", "/* a { b: c } */"),
        ("</style>", "<!-- </style> -->"),
        ("let a;", "// let a;"),
        ("</script>", "<!-- </script> -->"),
        ("<p>a</p>", "<!-- <p>a</p> -->"),
    ] {
        let at = html.find(line).expect("a line of the text");
        let shown = toggled(&buffer("html", html), &Selection::point(at), Either);
        let shown = shown.replace("#[|]#", "");
        assert_eq!(shown, html.replace(line, commented), "{line}");
    }

    // Each group is in its own language, and they are toggled together.
    let ranges = ["a {", "let"].map(|text| Range::point(html.find(text).expect("in the text")));
    let selection = Selection::new(ranges.into_iter().collect(), 0);
    let shown = toggled(&buffer("html", html), &selection, Either);
    assert!(shown.contains("b: c } */") && shown.contains("// "), "{shown}");
}

#[test]
fn a_doc_comment_is_uncommented_in_the_language_it_documents() {
    if !built(&["rust", "markdown", "markdown-rustdoc"]) {
        return;
    }
    check("rust", Either, "/// a #[b|]#\nfn c() {}\n", "a #[b|]#\nfn c() {}\n");
}

#[test]
fn commenting_random_text_and_toggling_again_gives_it_back() {
    let mut seed = 7u64;
    let mut random = |below: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % below as u64) as usize
    };
    let parts = ["a", " ", "\n", "/", "//", "/* ", "字", "\t", "\r\n", "#"];
    for _ in 0..1_000 {
        let text: String = (0..=random(14)).map(|_| parts[random(parts.len())]).collect();
        let len = text.chars().count();
        let ranges = (0..=random(3))
            .map(|_| Range::new(random(len + 1), random(len + 1)))
            .map(|range| range.grapheme_aligned(RopeSlice::from(&*text)))
            .collect();
        let selection = Selection::new(ranges, 0);
        for (language, style) in
            ["rust", "css", "bash"].into_iter().flat_map(|l| [Either, Line, Block].map(|s| (l, s)))
        {
            let toggle = |text: &Rope, selection: &Selection| {
                let buffer = buffer(language, &text.to_string());
                let context = IndentContext::new(&buffer, &LANGUAGES, &EditorConfig::default());
                let txn = context.toggle_comments(selection, style).expect("comment tokens");
                let mut text = text.clone();
                assert!(txn.apply(&mut text));
                (text, txn.selection().unwrap_or(selection).clone())
            };
            let (commented, selected) = toggle(&Rope::from(&*text), &selection);
            if commented.len_chars() > len {
                let back = toggle(&commented, &selected).0;
                assert_eq!(back, text, "{language} {style:?} {selection:?} {commented:?}");
            }
        }
    }
}
