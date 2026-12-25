use std::path::PathBuf;

use serde_json::json;

use super::*;

fn server(name: &str) -> ServerKey {
    ServerKey { name: name.into(), root: PathBuf::from("/w") }
}

#[test]
fn the_first_server_in_configured_order_with_something_to_say_is_shown() {
    let answers = [
        (server("pyright"), Some("def compute(n: int)".to_string())),
        (server("ruff"), Some("compute".to_string())),
    ];

    assert_eq!(first_with_content(&answers), Some("def compute(n: int)"));
}

#[test]
fn a_server_with_nothing_to_say_is_passed_over_for_the_next() {
    let answers =
        [(server("ruff"), None), (server("pyright"), Some("def compute(n: int)".to_string()))];

    assert_eq!(first_with_content(&answers), Some("def compute(n: int)"));
}

#[test]
fn nothing_from_anyone_is_nothing_to_show() {
    assert_eq!(first_with_content(&[(server("ruff"), None), (server("pyright"), None)]), None);
    assert_eq!(first_with_content(&[]), None);
}

#[test]
fn markup_content_is_read() {
    let result = json!({ "contents": { "kind": "markdown", "value": "fn compute(n: i32)" } });

    assert_eq!(contents_of(result).as_deref(), Some("fn compute(n: i32)"));
}

#[test]
fn a_bare_string_is_read() {
    assert_eq!(contents_of(json!({ "contents": "i32" })).as_deref(), Some("i32"));
}

#[test]
fn an_array_of_marked_strings_is_joined() {
    let result = json!({ "contents": [
        { "language": "rust", "value": "fn compute(n: i32) -> i32" },
        "Doubles its argument.",
    ]});

    assert_eq!(
        contents_of(result).as_deref(),
        Some("```rust\nfn compute(n: i32) -> i32\n```\n\nDoubles its argument.")
    );
}

#[test]
fn a_server_with_nothing_to_say_produces_nothing() {
    assert_eq!(contents_of(Value::Null), None);
    assert_eq!(contents_of(json!({ "contents": "" })), None);
    assert_eq!(contents_of(json!({ "contents": "   \n  \n" })), None);
    assert_eq!(contents_of(json!({ "contents": [] })), None);
}

#[test]
fn contents_that_are_not_prose_at_all_are_nothing_to_show() {
    assert_eq!(contents_of(json!({ "contents": null })), None);
    assert_eq!(contents_of(json!({ "contents": 42 })), None);
    assert_eq!(contents_of(json!({ "contents": true })), None);
}

#[test]
fn markdown_is_kept_for_the_panel_to_draw() {
    let markdown = "```rust\nfn compute(n: i32)\n```\nDoubles it.";

    assert_eq!(contents_of(json!({ "contents": markdown })).as_deref(), Some(markdown));
}

#[test]
fn a_long_answer_is_kept_whole() {
    let long = (0..100).map(|n| format!("line {n}")).collect::<Vec<_>>().join("\n");

    let shown = contents_of(json!({ "contents": long.clone() })).expect("some text");

    assert_eq!(shown, long);
}

#[test]
fn a_pathological_run_of_blank_lines_costs_nothing() {
    let padded = format!("{}fn compute(n: i32)", "\n".repeat(100_000));

    assert_eq!(contents_of(json!({ "contents": padded })).as_deref(), Some("fn compute(n: i32)"));
}
