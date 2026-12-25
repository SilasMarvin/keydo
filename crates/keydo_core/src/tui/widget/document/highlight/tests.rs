use ratatui::style::Color;
use ropey::Rope;

use super::*;

#[test]
fn one_line_per_doc_line_without_syntax() {
    let rope = Rope::from_str("alpha\nbeta\ngamma\n");
    let base = Style::new().fg(Color::White);
    let lines = highlight_lines(
        rope.slice(..),
        None,
        &LanguageRegistry::default(),
        &Theme::default(),
        0..3,
        base,
    );

    assert_eq!(lines.len(), 3);
    assert_eq!(lines[0].spans.iter().map(|s| s.content.as_ref()).collect::<String>(), "alpha");
    assert_eq!(lines[1].spans.iter().map(|s| s.content.as_ref()).collect::<String>(), "beta");
    assert_eq!(lines[2].spans.iter().map(|s| s.content.as_ref()).collect::<String>(), "gamma");
    assert_eq!(lines[0].spans[0].style.fg, Some(Color::White), "base fg applied");
}

#[test]
fn emits_only_the_requested_range() {
    let rope = Rope::from_str("one\ntwo\nthree\nfour\n");
    let lines = highlight_lines(
        rope.slice(..),
        None,
        &LanguageRegistry::default(),
        &Theme::default(),
        1..3,
        Style::default(),
    );

    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0].spans.iter().map(|s| s.content.as_ref()).collect::<String>(), "two");
    assert_eq!(lines[1].spans.iter().map(|s| s.content.as_ref()).collect::<String>(), "three");
}

#[test]
fn final_line_without_trailing_newline() {
    let rope = Rope::from_str("first\nlast");
    let lines = highlight_lines(
        rope.slice(..),
        None,
        &LanguageRegistry::default(),
        &Theme::default(),
        0..2,
        Style::default(),
    );

    assert_eq!(lines.len(), 2);
    assert_eq!(lines[1].spans.iter().map(|s| s.content.as_ref()).collect::<String>(), "last");
}

#[test]
fn splits_on_every_line_ending_ropey_recognizes() {
    // LF, CR and CRLF break; VT, FF, NEL, LS and PS are ordinary characters and stay
    // inside their line.
    let rope = Rope::from_str("crlf\r\nff\u{000C}cr\rls\u{2028}lf\n");
    assert_eq!(rope.len_lines(), 4);
    let lines = highlight_lines(
        rope.slice(..),
        None,
        &LanguageRegistry::default(),
        &Theme::default(),
        0..3,
        Style::default(),
    );

    let content: Vec<String> =
        lines.iter().map(|l| l.spans.iter().map(|s| s.content.as_ref()).collect()).collect();
    assert_eq!(
        content,
        ["crlf", "ff\u{000C}cr", "ls\u{2028}lf"],
        "one line per break, no stray CR"
    );
}

#[test]
#[allow(clippy::reversed_empty_ranges, reason = "the inverted range is the point")]
fn empty_and_inverted_ranges_yield_nothing() {
    let rope = Rope::from_str("a\nb\n");
    let slice = rope.slice(..);
    let loader = LanguageRegistry::default();
    let theme = Theme::default();
    assert!(highlight_lines(slice, None, &loader, &theme, 1..1, Style::default()).is_empty());
    assert!(highlight_lines(slice, None, &loader, &theme, 5..2, Style::default()).is_empty());
}
