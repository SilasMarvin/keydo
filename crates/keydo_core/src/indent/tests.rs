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
