use super::*;

fn text_at(markdown: &str, width: Option<u16>) -> Vec<String> {
    Prose::from_markdown(
        Header::OpeningFences,
        markdown,
        Layout::new(width),
        &MarkdownStyles::default(),
        &NoHighlight,
    )
    .lines
    .iter()
    .map(|line| line.spans.iter().map(|span| span.content.as_ref()).collect())
    .collect()
}

fn text(markdown: &str) -> Vec<String> {
    text_at(markdown, Some(40))
}

#[test]
fn headings_and_links_lose_their_markup() {
    assert_eq!(text("# Event\n\nSee [`read`](fn.read.html)."), ["Event", "See read."]);
}

#[test]
fn an_intra_doc_link_is_drawn_as_its_text() {
    assert_eq!(text("Keys must implement [`Ord`]."), ["Keys must implement Ord."]);
}

#[test]
fn a_paragraphs_lines_join_up_and_wrap_at_spaces() {
    assert_eq!(text_at("one two\nthree four", Some(10)), ["one two", "three four"]);
    assert_eq!(text_at("one two\nthree four", None), ["one two three four"]);
}

#[test]
fn a_wrapped_list_item_hangs_under_its_text() {
    assert_eq!(text_at("* one two three", Some(10)), ["• one two", "  three"]);
}

#[test]
fn a_line_breaking_at_a_space_starts_on_the_next_word() {
    assert_eq!(text_at("abcd `e f`", Some(4)), ["abcd", "e f"]);
}

#[test]
fn html_is_shown_as_written() {
    assert_eq!(text("Returns Vec<String>."), ["Returns Vec<String>."]);
}

#[test]
fn a_wrapped_quote_keeps_its_bar() {
    assert_eq!(text_at("> one two three", Some(9)), ["│ one two", "│ three"]);
}

#[test]
fn a_numbered_items_lines_hang_under_its_text() {
    assert_eq!(text_at("1. one two three", Some(9)), ["1. one", "   two", "   three"]);
}

#[test]
fn an_empty_code_block_takes_no_lines() {
    assert_eq!(text("Text.\n\n```\n```"), ["Text."]);
}

#[test]
fn a_tab_takes_its_columns_in_code_and_text() {
    assert_eq!(text("```\nstruct T {\n\tA int\n}\n```"), ["struct T {", "    A int", "}"]);
    assert_eq!(text("a\tb"), ["a    b"]);
}

#[test]
fn an_empty_last_item_leaves_its_bullet_behind() {
    assert_eq!(text("- a\n-\n\ntext after"), ["• a", "", "text after"]);
}

#[test]
fn an_item_holding_only_a_list_keeps_its_bullet() {
    assert_eq!(text("- - a\n- b"), ["• ", "  • a", "• b"]);
}

#[test]
fn table_columns_line_up() {
    let table = "| name | type |\n| --- | --- |\n| x | i32 |";

    assert_eq!(text(table), ["name  type", "x     i32 "]);
}

#[test]
fn a_word_wider_than_the_line_is_broken() {
    assert_eq!(text_at("abcdefgh", Some(5)), ["abcde", "fgh"]);
}

#[test]
fn a_word_changing_style_partway_breaks_at_a_space_and_not_inside_it() {
    assert_eq!(text_at("abc `Vec`.", Some(7)), ["abc", "Vec."]);
}

/// `code` in a block laid out by `layout`, each char highlighted apart from the next.
fn highlighted(code: &str, layout: Layout) -> Vec<String> {
    let by_char = |_: Option<&str>, code: &str| {
        let spans = |line: &str| -> Vec<Span<'static>> {
            line.chars().map(|ch| Span::raw(ch.to_string())).collect()
        };
        Some(code.split('\n').map(|line| Line::from(spans(line))).collect())
    };
    let markdown = format!("Text.\n\n```lean\n{code}\n```");
    Prose::from_markdown(Header::Absent, &markdown, layout, &MarkdownStyles::default(), &by_char)
        .lines
        .iter()
        .skip(2)
        .map(|line| line.spans.iter().map(|span| span.content.as_ref()).collect())
        .collect()
}

#[test]
fn a_long_code_line_wraps_at_spaces_and_hangs_under_its_start() {
    assert_eq!(
        highlighted("⊢ n + 1 + b = b + (n + 1)", Layout::new(Some(20))),
        ["  ⊢ n + 1 + b = b +", "    (n + 1)"]
    );
}

#[test]
fn a_code_token_wider_than_the_line_is_broken_where_it_runs_out() {
    assert_eq!(highlighted("abcdefgh", Layout::new(Some(6))), ["  abcd", "    ef", "    gh"]);
}

#[test]
fn code_blocks_sit_as_far_in_as_the_layout_says() {
    let flush = Layout::new(Some(12)).code_indent(0);

    assert_eq!(highlighted("⊢ n + 1 = 1 + n", flush), ["⊢ n + 1 = 1", "  + n"]);
}

#[test]
fn list_items_take_their_markers() {
    assert_eq!(
        text("Steps:\n\n* first\n* second\n\n1. one\n2. two"),
        ["Steps:", "", "• first", "• second", "", "1. one", "2. two"]
    );
}

#[test]
fn a_heading_sits_on_what_it_heads() {
    assert_eq!(text("Intro.\n\n# Panics\n\nIf empty."), ["Intro.", "", "Panics", "If empty."]);
}

#[test]
fn a_code_block_is_set_off_even_under_a_heading() {
    assert_eq!(text("# Examples\n\n```\nlet a = 1;\n```"), ["Examples", "", "  let a = 1;"]);
}

#[test]
fn an_opening_signature_is_drawn_flush_and_ruled_off() {
    let markdown = "```python\ndef cwd() -> Path\n```\nReturns the directory.";

    assert_eq!(
        text_at(markdown, Some(20)),
        ["def cwd() -> Path", &"─".repeat(20), "Returns the", "directory."]
    );
}

#[test]
fn the_servers_rule_under_the_header_is_the_headers_own() {
    let markdown = "```python\ndef cwd() -> Path\n```\n---\nReturns the directory.";

    assert_eq!(
        text_at(markdown, Some(40)),
        ["def cwd() -> Path", &"─".repeat(40), "Returns the directory."]
    );
    assert_eq!(
        Prose::from_markdown(
            Header::OpeningFences,
            markdown,
            Layout::new(Some(40)),
            &MarkdownStyles::default(),
            &NoHighlight
        )
        .header_rows,
        2
    );
}

#[test]
fn a_given_header_is_ruled_off_and_code_opening_the_markdown_stays_an_example() {
    let header = Header::Code { code: "fn a()", language: None };

    let prose = Prose::from_markdown(
        header,
        "```\nexample();\n```",
        Layout::new(Some(20)),
        &MarkdownStyles::default(),
        &NoHighlight,
    );

    let text: Vec<String> = prose
        .lines
        .iter()
        .map(|line| line.spans.iter().map(|span| span.content.as_ref()).collect())
        .collect();
    assert_eq!(text, ["fn a()", &"─".repeat(20), "  example();"]);
    assert_eq!(prose.header_rows, 2);
}

#[test]
fn a_given_header_alone_draws_no_rule() {
    let header = Header::Code { code: "fn a()", language: None };

    assert_eq!(
        Prose::from_markdown(
            header,
            "",
            Layout::new(None),
            &MarkdownStyles::default(),
            &NoHighlight
        )
        .lines
        .len(),
        1
    );
}

#[test]
fn opening_code_is_body_unless_asked_to_be_the_header() {
    let markdown = "```\nexample();\n```\nText.";

    let prose = Prose::from_markdown(
        Header::Absent,
        markdown,
        Layout::new(Some(20)),
        &MarkdownStyles::default(),
        &NoHighlight,
    );

    assert_eq!(prose.header_rows(), 0);
    assert!(
        prose.lines()[0].spans.iter().any(|span| span.content == "  "),
        "indented as an example"
    );
}

#[test]
fn a_blank_header_draws_nothing() {
    let header = Header::Code { code: "  ", language: None };

    let prose = Prose::from_markdown(
        header,
        "Text.",
        Layout::new(None),
        &MarkdownStyles::default(),
        &NoHighlight,
    );

    assert_eq!(prose.lines().len(), 1);
    assert_eq!(prose.header_rows(), 0);
}

#[test]
fn a_header_alone_draws_no_rule() {
    assert_eq!(text("```rust\nfn a()\n```"), ["fn a()"]);
}

#[test]
fn a_code_block_after_prose_is_not_a_header() {
    assert_eq!(text("Text.\n\n```\nlet a = 1;\n```"), ["Text.", "", "  let a = 1;"]);
}

#[test]
fn a_rule_spans_the_width() {
    assert_eq!(text_at("a\n\n---\n\nb", Some(4)), ["a", "────", "b"]);
}

#[test]
fn a_code_block_is_handed_to_the_highlighter_with_its_language() {
    let seen = std::cell::RefCell::new(None);
    let highlight = |language: Option<&str>, code: &str| {
        *seen.borrow_mut() = Some((language.map(str::to_string), code.to_string()));
        None
    };

    Prose::from_markdown(
        Header::OpeningFences,
        "```rust,ignore\nlet a = 1;\n```",
        Layout::new(None),
        &MarkdownStyles::default(),
        &highlight,
    );

    assert_eq!(seen.into_inner(), Some((Some("rust".into()), "let a = 1;".into())));
}

#[test]
fn a_cut_short_view_ends_before_a_heading_and_the_blank_above_it() {
    let prose = Prose::from_markdown(
        Header::OpeningFences,
        "One.\n\n# Examples\n\nTwo.",
        Layout::new(Some(40)),
        &MarkdownStyles::default(),
        &NoHighlight,
    );

    assert_eq!(prose.rows_to_show(3), 1, "One. / blank / Examples");
    assert_eq!(prose.rows_to_show(10), 4, "all of it");
}
