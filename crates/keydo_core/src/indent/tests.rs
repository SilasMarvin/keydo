use std::num::NonZeroU16;

use ropey::Rope;
use ropey::RopeSlice;

use super::*;

fn tab_width(width: u16) -> NonZeroU16 {
    NonZeroU16::new(width).expect("not zero")
}

fn spaces(width: u8, tabs: u16) -> Indentation {
    Indentation::new(IndentStyle::Spaces(width), tab_width(tabs))
}

#[test]
fn an_indent_unit_is_one_tab_or_up_to_sixteen_spaces() {
    assert_eq!("\t".parse::<IndentStyle>().unwrap(), IndentStyle::Tabs);
    assert_eq!("  ".parse::<IndentStyle>().unwrap(), IndentStyle::Spaces(2));
    assert_eq!(" ".repeat(16).parse::<IndentStyle>().unwrap(), IndentStyle::Spaces(16));
    for bad in ["", "\t\t", " \t", "x", &" ".repeat(17)] {
        assert!(bad.parse::<IndentStyle>().is_err(), "{bad:?} is not an indent unit");
    }
}

#[test]
fn test_indent_level() {
    let indentation = spaces(4, 4);
    assert_eq!(indentation.level_of(RopeSlice::from("        fn new")), 2);
    assert_eq!(indentation.level_of(RopeSlice::from("\t\t\tfn new")), 3);
    // 1 tab, 4 spaces, tab
    assert_eq!(indentation.level_of(RopeSlice::from("\t    \tfn new")), 3);
    // 3 spaces and a tab make one tab stop
    assert_eq!(indentation.level_of(RopeSlice::from("   \t \tfn new")), 2);
}

#[test]
fn test_large_indent_level() {
    let indentation = spaces(16, 16);
    assert_eq!(indentation.level_of(RopeSlice::from(&*" ".repeat(16))), 1);
    assert_eq!(indentation.level_of(RopeSlice::from(&*format!("{}fn new", " ".repeat(32)))), 2);
}

#[test]
fn adding_levels_appends_units_and_removing_them_cuts_whole_columns() {
    let indentation = spaces(4, 4);
    assert_eq!(indentation.add_levels("  ".into(), 1), "      ");
    assert_eq!(indentation.add_levels("        ".into(), -1), "    ");
    assert_eq!(indentation.add_levels("    ".into(), -3), "", "never below nothing");

    let tabs = Indentation::new(IndentStyle::Tabs, tab_width(4));
    assert_eq!(tabs.add_levels("\t".into(), 2), "\t\t\t");
    assert_eq!(tabs.add_levels("  \t\t".into(), -1), "  \t", "the first tab reaches column 4");
}

#[test]
fn normalizing_keeps_the_width_in_the_buffer_style() {
    let mut dst = Tendril::new();
    let replaced = spaces(4, 4).normalize(RopeSlice::from(""), RopeSlice::from("\t  x"), &mut dst);
    assert_eq!((replaced, dst.as_str()), (3, "      "));

    let mut dst = Tendril::new();
    let tabs = Indentation::new(IndentStyle::Tabs, tab_width(4));
    let replaced = tabs.normalize(RopeSlice::from("ab"), RopeSlice::from("\t      x"), &mut dst);
    assert_eq!((replaced, dst.as_str()), (7, "\t\t"), "the tab after `ab` is two columns");
}

fn detect(text: &str) -> Option<IndentStyle> {
    auto_detect_indent_style(&Rope::from(text))
}

#[test]
fn detection_finds_the_step_most_lines_indent_by() {
    assert_eq!(detect("a {\n  b {\n    c\n  }\n  d\n}\n"), Some(IndentStyle::Spaces(2)));
    assert_eq!(detect("a {\n\tb {\n\t\tc\n\t}\n}\n"), Some(IndentStyle::Tabs));
    assert_eq!(
        detect("fn a() {\n    b();\n\n    if c {\n        d();\n    }\n}\n"),
        Some(IndentStyle::Spaces(4)),
        "blank lines don't reset the step"
    );
}

#[test]
fn detection_gives_up_without_a_clear_winner() {
    assert_eq!(detect("no indentation\nat all\n"), None);
    assert_eq!(detect("a\n  b\nc\n    d\n"), None, "one step of 2 against one of 4");
}

#[test]
fn single_space_steps_count_for_half() {
    // Doc comment alignment steps by one space; it shouldn't outvote the code's two.
    let text = "/**\n * a\n */\n/**\n * b\n */\n/**\n * c\n */\nx {\n  y\n}\nz {\n  w\n}\n";
    assert_eq!(detect(text), Some(IndentStyle::Spaces(2)));
}

#[test]
fn every_source_outranks_the_ones_after_it() {
    let editor = EditorConfig::default();
    let language = LanguageIndent { tab_width: tab_width(2), unit: IndentStyle::Spaces(2) };
    let mut sources = IndentSources::default();
    assert_eq!(
        sources.resolve(None, &editor),
        Indentation::new(editor.indent_style, editor.tab_width)
    );
    assert_eq!(sources.resolve(Some(&language), &editor), spaces(2, 2));

    sources.detected = Some(IndentStyle::Tabs);
    assert_eq!(
        sources.resolve(Some(&language), &editor),
        Indentation::new(IndentStyle::Tabs, tab_width(2)),
        "detection decides the style, not the tab width"
    );

    sources.editorconfig_style = Some(IndentStyle::Spaces(3));
    sources.editorconfig_tab_width = Some(tab_width(8));
    assert_eq!(sources.resolve(Some(&language), &editor), spaces(3, 8));

    sources.manual = Some(IndentStyle::Spaces(1));
    assert_eq!(sources.resolve(Some(&language), &editor), spaces(1, 8));
}

#[test]
fn test_relative_indent() {
    use super::engine::ComputedIndent;

    let indentation = spaces(4, 4);
    let no_align = [
        ComputedIndent::default(),
        ComputedIndent { indent: 1, ..Default::default() },
        ComputedIndent { indent: 5, outdent: 1, ..Default::default() },
    ];
    let align = no_align
        .clone()
        .map(|indent| ComputedIndent { align: Some(RopeSlice::from("12345")), ..indent });
    let different_align =
        ComputedIndent { align: Some(RopeSlice::from("123456")), ..Default::default() };

    // Relative and absolute agree when the other line is indented as computed.
    let check_consistency = |indent: &ComputedIndent, other: &ComputedIndent| {
        let other_whitespace = other.to_string(&indentation);
        assert_eq!(
            indent.relative_indent(other, RopeSlice::from(other_whitespace.as_str()), &indentation),
            Some(indent.to_string(&indentation))
        );
    };
    for a in &no_align {
        for b in &no_align {
            check_consistency(a, b);
        }
    }
    for a in &align {
        for b in &align {
            check_consistency(a, b);
        }
    }

    // Lines aligned differently can't be compared.
    let whitespace = RopeSlice::from("      ");
    assert_eq!(align[0].relative_indent(&no_align[0], whitespace, &indentation), None);
    assert_eq!(align[0].relative_indent(&different_align, whitespace, &indentation), None);
}

mod with_grammars {
    use std::sync::LazyLock;

    use super::*;
    use crate::buffer::core::Buffer;
    use crate::syntax::LanguageRegistry;
    use crate::transaction::Transaction;

    static LANGUAGES: LazyLock<LanguageRegistry> =
        LazyLock::new(LanguageRegistry::from_source_tree);

    /// A buffer of `text` in `language` with its syntax tree, or `None`, after saying so, when the
    /// language's grammar isn't built.
    fn buffer(language: &str, text: &str) -> Option<Buffer> {
        let language = LANGUAGES.language_for_name(language).expect("a built-in language");
        let buffer = Buffer::builder()
            .from_rope("test", Rope::from(text))
            .with_language(language)
            .with_languages(&LANGUAGES)
            .build()
            .expect("a memory buffer builds");
        if buffer.language().and_then(|state| state.syntax.as_ref()).is_none() {
            eprintln!("skipping: the grammar isn't built; `kdc --setup` builds the grammars");
            return None;
        }
        Some(buffer)
    }

    fn context<'a>(buffer: &'a Buffer, heuristic: IndentHeuristic) -> IndentContext<'a> {
        let editor = EditorConfig { indent_heuristic: heuristic, ..EditorConfig::default() };
        IndentContext::new(buffer, &LANGUAGES, &editor)
    }

    #[test]
    fn test_treesitter_format_reindents_messy_rust() {
        let messy = "fn foo() {\nlet x = 1;\n      if x > 0 {\n   x + 1\n} else {\n            x - 1\n   }\n}\n";
        let expected = "fn foo() {\n    let x = 1;\n    if x > 0 {\n        x + 1\n    } else {\n        x - 1\n    }\n}\n";
        let Some(buffer) = buffer("rust", messy) else { return };

        let mut rope = buffer.rope().clone();
        let changes = context(&buffer, IndentHeuristic::default()).reindent(0..rope.len_lines());
        assert!(Transaction::change(&rope, changes.into_iter()).apply(&mut rope));
        assert_eq!(rope.to_string(), expected);

        let buffer = self::buffer("rust", expected).expect("built above");
        let again = context(&buffer, IndentHeuristic::default()).reindent(0..rope.len_lines());
        assert!(again.is_empty(), "a second pass changed {again:?}");
    }

    #[test]
    fn a_new_line_after_a_trailing_comment_with_crlf_is_in_the_block() {
        let text = "fn a() { // c\r\n    b();\r\n}\r\n";
        let Some(buffer) = buffer("rust", text) else { return };
        let context = context(&buffer, IndentHeuristic::TreeSitter);
        assert_eq!(context.indent_for_new_line(0, 13, 0), "    ");
    }

    #[test]
    fn each_heuristic_indents_a_new_line_its_own_way() {
        // Indented two spaces a level, in a buffer that indents by four.
        let text = "fn a() {\n  if b {\n    c();\n  }\n}\n";
        let Some(mut buffer) = buffer("rust", text) else { return };
        buffer.set_indent_override(Some(IndentStyle::Spaces(4)));
        let end_of_if = "fn a() {\n  if b {".chars().count();

        let indent = |heuristic| context(&buffer, heuristic).indent_for_new_line(1, end_of_if, 1);
        assert_eq!(
            indent(IndentHeuristic::Simple),
            "",
            "the line's whole levels, of which it has none"
        );
        assert_eq!(indent(IndentHeuristic::TreeSitter), "        ", "two levels of four");
        assert_eq!(indent(IndentHeuristic::Hybrid), "      ", "one level deeper than the `if`");
    }

    #[test]
    fn a_line_inside_a_multiline_string_keeps_its_whitespace() {
        let text = "fn a() {\n    let s = \"\n  kept\n\";\n}\n";
        let Some(buffer) = buffer("rust", text) else { return };
        let context = context(&buffer, IndentHeuristic::default());
        assert_eq!(context.indent_for_line(2).as_deref(), Some("  "));
        assert!(context.is_opaque_interior("fn a() {\n    let s = \"\n  ".chars().count()));
        assert_eq!(context.indent_for_line(1).as_deref(), Some("    "));
    }

    #[test]
    fn a_closing_bracket_is_an_outdent_token() {
        let text = "fn a() {\n    b();\n}\n";
        let Some(buffer) = buffer("rust", text) else { return };
        let context = context(&buffer, IndentHeuristic::default());
        assert!(context.is_outdent_token_at(text.find('}').expect("a brace")));
        assert!(!context.is_outdent_token_at(text.find('b').expect("a call")));
    }

    #[test]
    fn a_comment_continues_with_its_longest_token() {
        let text = "/// doc\n// line\nlet s = \"// not a comment\";\n";
        let Some(buffer) = buffer("rust", text) else { return };
        let context = context(&buffer, IndentHeuristic::default());
        assert_eq!(context.continued_comment_token(0), Some("///"));
        assert_eq!(context.continued_comment_token(1), Some("//"));
        assert_eq!(context.continued_comment_token(2), None);
        assert_eq!(context.is_comment_at(text.find("line").expect("a comment")), Some(true));
    }

    #[test]
    fn a_shebang_is_not_a_comment_to_continue() {
        let text = "#!/usr/bin/env python\n# a comment\n";
        let Some(buffer) = buffer("python", text) else { return };
        let context = context(&buffer, IndentHeuristic::default());
        assert_eq!(context.continued_comment_token(0), None);
        assert_eq!(context.continued_comment_token(1), Some("#"));
    }

    #[test]
    fn without_a_syntax_tree_indentation_and_comments_come_from_the_text() {
        let buffer = Buffer::builder()
            .from_rope("plain", Rope::from("  a\n-- b\n"))
            .build()
            .expect("a memory buffer builds");
        let context = context(&buffer, IndentHeuristic::TreeSitter);
        assert_eq!(context.indent_for_new_line(0, 3, 0), "  ");
        assert_eq!(context.indent_for_line(0), None);
        assert_eq!(context.continued_comment_token(1), None, "no language, no tokens");
    }
}
