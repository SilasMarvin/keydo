use keydo_core::tui::markdown::Header;
use keydo_core::tui::markdown::Layout;
use keydo_core::tui::markdown::MarkdownStyles;
use keydo_core::tui::markdown::NoHighlight;
use keydo_core::tui::markdown::Prose;

use super::*;

fn drawn(text: &str) -> Vec<String> {
    let markdown = plain_as_markdown(text);
    Prose::from_markdown(
        Header::Absent,
        &markdown,
        Layout::new(None),
        &MarkdownStyles::default(),
        &NoHighlight,
    )
    .lines()
    .iter()
    .map(|line| line.spans.iter().map(|span| span.content.as_ref()).collect())
    .collect()
}

#[test]
fn a_blank_line_of_spaces_still_parts_paragraphs() {
    assert_eq!(drawn("first\n   \nsecond"), ["first", "", "second"]);
}

#[test]
fn a_tab_of_indent_takes_its_columns() {
    assert_eq!(drawn("\tindented"), ["\u{a0}\u{a0}\u{a0}\u{a0}indented"]);
}

#[test]
fn plain_text_is_drawn_as_written() {
    let text = "Returns Vec<String>.\nSee _this_ *and* [that].\n    indented\n\n1. not a list";

    assert_eq!(
        drawn(text),
        [
            "Returns Vec<String>.",
            "See _this_ *and* [that].",
            "\u{a0}\u{a0}\u{a0}\u{a0}indented",
            "",
            "1. not a list",
        ]
    );
}
