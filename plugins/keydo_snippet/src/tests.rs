use keydo_core::indent::IndentWidth;
use keydo_core::indent::TabWidth;
use keydo_stdx::range::Range;

use super::*;

fn spaces(width: u8) -> Indentation {
    Indentation::spaces(IndentWidth::new(width).unwrap()).with_tab_width(TabWidth::new(4).unwrap())
}

fn expanded(snippet: &str) -> Expansion {
    Snippet::parse(snippet).expand(
        Indent::Adjusted { line_indent: "", indentation: spaces(4) },
        "\n",
        |_| Variable::Unknown,
    )
}

/// Each tabstop's number and the text at its first range.
fn stops(expansion: &Expansion) -> Vec<(u32, String)> {
    let text: Vec<char> = expansion.text.chars().collect();
    expansion
        .tabstops
        .iter()
        .map(|tabstop| {
            let Range { start, end } = tabstop.ranges[0];
            (tabstop.number, text[start..end].iter().collect())
        })
        .collect()
}

#[test]
fn tabstops_are_visited_in_number_order_with_the_final_cursor_last() {
    let expansion = expanded("fn ${2:name}(${1:arg}) {$0}");

    assert_eq!(expansion.text, "fn name(arg) {}");
    assert_eq!(stops(&expansion), [(1, "arg".into()), (2, "name".into()), (0, String::new())]);
    assert_eq!(expansion.tabstops[2].ranges, [Range { start: 14, end: 14 }]);
}

#[test]
fn a_snippet_without_a_final_cursor_ends_at_its_end() {
    let expansion = expanded("init_logging($1)");

    let last = expansion.tabstops.last().expect("a final cursor");
    assert_eq!((last.number, last.ranges[0]), (0, Range { start: 14, end: 14 }));
}

#[test]
fn a_mirror_repeats_its_tabstops_placeholder_and_lands_with_it() {
    let expansion = expanded("let ${1:x} = 1; $1 += 2;");

    assert_eq!(expansion.text, "let x = 1; x += 2;");
    let mirrored = [Range { start: 4, end: 5 }, Range { start: 11, end: 12 }];
    assert_eq!(expansion.tabstops[0].ranges, mirrored);
}

#[test]
fn nested_placeholders_land_inside_their_parents() {
    let expansion = expanded("${1:Vec<${2:T}>}");

    assert_eq!(expansion.text, "Vec<T>");
    assert_eq!(stops(&expansion)[..2], [(1, "Vec<T>".into()), (2, "T".into())]);
}

#[test]
fn a_choice_goes_in_as_its_first_option() {
    assert_eq!(expanded("${1|one,two\\,three|}").text, "one");
}

#[test]
fn escapes_are_text() {
    assert_eq!(expanded("\\$1 \\} \\\\").text, "$1 } \\");
}

#[test]
fn what_does_not_parse_goes_in_as_text() {
    for malformed in
        ["cost: $ 5 ${", "${1:abc", "x${1|a,b", "${1x}", "${a.b}", "${1 }", "$99999999999"]
    {
        assert_eq!(expanded(malformed).text, malformed, "{malformed}");
    }
    assert_eq!(expanded("${1/a/b").text, "${1/a/b", "a transform cut short");
    assert_eq!(expanded("end\\").text, "end\\", "a backslash at the end");
}

#[test]
fn a_malformed_tabstop_leaves_the_rest_parsed() {
    let expansion = expanded("${1x} f($2)");

    assert_eq!(expansion.text, "${1x} f()");
    assert_eq!(expansion.tabstops[0].number, 2);
}

#[test]
fn a_variable_is_its_value_or_else_its_default() {
    let snippet = Snippet::parse("$KNOWN ${UNKNOWN:fallback} $NAMELESS [$EMPTY] [${EMPTY:x}]");

    let expansion = snippet.expand(
        Indent::Adjusted { line_indent: "", indentation: spaces(4) },
        "\n",
        |name| match name {
            "KNOWN" => Variable::Set("value".into()),
            "EMPTY" => Variable::Unset,
            _ => Variable::Unknown,
        },
    );

    assert_eq!(
        expansion.text, "value fallback NAMELESS [] [x]",
        "unknown, its name; unset, nothing"
    );
}

#[test]
fn a_transform_is_read_past_and_not_applied() {
    let expansion = expanded("${1:a}${1/(.*)/${1:/upcase}/g} ${TM_FILENAME/x/y/}");

    assert_eq!(expansion.text, "aa TM_FILENAME");
}

#[test]
fn line_breaks_take_the_buffers_ending_and_the_lines_indent() {
    let snippet = Snippet::parse("match $1 {\r\n\t$0\n}");

    let expansion = snippet.expand(
        Indent::Adjusted { line_indent: "    ", indentation: spaces(4) },
        "\r\n",
        |_| Variable::Unknown,
    );

    assert_eq!(expansion.text, "match  {\r\n        \r\n    }");
    assert_eq!(stops(&expansion), [(1, String::new()), (0, String::new())]);
    assert_eq!(expansion.tabstops[1].ranges[0], Range { start: 18, end: 18 });
}

#[test]
fn a_snippets_own_indentation_takes_the_buffers_style() {
    let snippet = Snippet::parse("if $1 {\n\t$0\n}");
    let tabs = Indentation::tabs(TabWidth::new(4).unwrap());

    assert_eq!(
        snippet
            .expand(Indent::Adjusted { line_indent: "\t", indentation: tabs }, "\n", |_| {
                Variable::Unknown
            })
            .text,
        "if  {\n\t\t\n\t}"
    );
    assert_eq!(
        Snippet::parse("if $1 {\n    $0\n}")
            .expand(Indent::Adjusted { line_indent: "", indentation: tabs }, "\n", |_| {
                Variable::Unknown
            })
            .text,
        "if  {\n\t\n}"
    );
    assert_eq!(
        snippet
            .expand(Indent::Adjusted { line_indent: "  ", indentation: spaces(2) }, "\n", |_| {
                Variable::Unknown
            })
            .text,
        "if  {\n    \n  }"
    );
}

#[test]
fn a_tab_in_a_snippet_is_one_level() {
    let snippet = Snippet::parse("{\n\t\t$0\n}");
    assert_eq!(
        snippet
            .expand(Indent::Adjusted { line_indent: "", indentation: spaces(2) }, "\n", |_| {
                Variable::Unknown
            })
            .text,
        "{\n    \n}"
    );
}

#[test]
fn a_placeholder_that_starts_a_line_is_indented_in_the_buffers_style() {
    let snippet = Snippet::parse("if $1 {\n${2:\tbody}\n\t${3:    more}\n}");
    assert_eq!(
        snippet
            .expand(Indent::Adjusted { line_indent: "  ", indentation: spaces(2) }, "\n", |_| {
                Variable::Unknown
            })
            .text,
        "if  {\n    body\n        more\n  }"
    );
    let tabs = Indentation::tabs(TabWidth::new(4).unwrap());
    assert_eq!(
        snippet
            .expand(Indent::Adjusted { line_indent: "\t", indentation: tabs }, "\n", |_| {
                Variable::Unknown
            })
            .text,
        "if  {\n\t\tbody\n\t\t\tmore\n\t}"
    );
}

#[test]
fn a_placeholder_naming_its_own_tabstop_stops_there() {
    assert_eq!(expanded("${1:a$1b}").text, "ab");
}

#[test]
fn offsets_count_chars_not_bytes() {
    let expansion = expanded("é${1:ü}$0");

    assert_eq!(expansion.tabstops[0].ranges, [Range { start: 1, end: 2 }]);
}

#[test]
fn unclosed_placeholders_nested_deep_read_as_text_without_rereading() {
    let deep = "${1:".repeat(200);

    assert_eq!(expanded(&deep).text, deep);
}

#[test]
fn mirrors_of_mirrors_stop_at_a_bounded_size() {
    let chain: String = (1..40).map(|n| format!("${{{n}:${}${}}}", n + 1, n + 1)).collect();

    let expansion = expanded(&chain);

    let landed: usize = expansion.tabstops.iter().map(|tabstop| tabstop.ranges.len()).sum();
    assert!(landed < 2 * MAX_ELEMENTS, "{landed} ranges");
}

#[test]
fn a_snippet_as_is_keeps_its_own_lines() {
    let snippet = Snippet::parse("if $1 {\n\t$0\n}");
    assert_eq!(snippet.expand(Indent::AsIs, "\n", |_| Variable::Unknown).text, "if  {\n\t\n}");
}

#[test]
fn a_level_counts_from_where_the_lines_own_indent_ends() {
    let tabs = Indentation::tabs(TabWidth::new(4).unwrap());
    let expanded = Snippet::parse("a\n\tb").expand(
        Indent::Adjusted { line_indent: "\t  ", indentation: tabs },
        "\n",
        |_| Variable::Unknown,
    );
    // Six columns, then a level of four: a tab to column 8 and two spaces.
    assert_eq!(expanded.text, "a\n\t  \t  b");
}
