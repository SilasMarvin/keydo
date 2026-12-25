use keydo_core::test::engine::Recorder;
use ropey::Rope;
use serde_json::json;

use super::*;

/// The queries the plugin was asked to search for, oldest first.
fn asked(recorder: &Recorder) -> Vec<(u64, u64, String)> {
    recorder
        .take_actions_of::<SearchWorkspaceSymbols>()
        .into_iter()
        .map(|query| (query.batch, query.generation, query.text.clone()))
        .collect()
}

#[test]
fn each_query_typed_into_a_project_search_asks_the_plugin_to_search_for_it() {
    let recorder = Arc::new(Recorder::default());
    let dispatch = DispatchBus::new(recorder.clone());
    let results = Results::default();
    let config = PickerConfig {
        title: String::new(),
        placeholder: String::new(),
        columns: columns(45),
        preview: None,
        debounce_ms: 0,
        recreate_injector_on_query_change: true,
    };
    let (_widget, injector): (SymbolsWidget, _) =
        PickerWidget::new(config, None, None, dispatch.clone());
    let typed = search_as_typed(dispatch, WindowId::new(3), 7, Arc::clone(&results));

    typed("par", &injector);
    typed("  ", &injector);
    typed("parse", &injector);

    assert_eq!(
        asked(&recorder),
        [(7, 1, "par".to_string()), (7, 3, "parse".to_string())],
        "an empty query is not a search, and still moves the generation on"
    );
    assert!(injector_for(&results, 7, 3).is_some(), "the newest query's answers are wanted");
    assert!(injector_for(&results, 7, 1).is_none(), "and the first one's no longer");
}

fn range(line: usize, character: usize) -> Value {
    json!({
        "start": { "line": line, "character": character },
        "end": { "line": line, "character": character + 4 },
    })
}

/// Twelve wide ASCII lines, so a column in it is the column the server counted.
fn ascii() -> Rope {
    Rope::from_str(&format!("{}\n", "x".repeat(40)).repeat(12))
}

/// A symbol whose declaration is its one line.
fn named(name: &str, line: usize, column: usize) -> Symbol {
    declared(name, line, column, line..=line)
}

fn declared(name: &str, line: usize, column: usize, spans: RangeInclusive<usize>) -> Symbol {
    Symbol {
        name: name.into(),
        kind: SymbolKind::Function,
        path: PathBuf::from("/w/a.py"),
        line,
        column,
        spans,
        shown: String::new(),
    }
}

fn server(name: &str) -> ServerKey {
    ServerKey { name: name.into(), root: PathBuf::from("/w") }
}

#[test]
fn two_servers_symbols_make_one_list_without_repeats() {
    let answers = [
        (server("pyright"), Some(vec![named("main", 1, 5), named("helper", 9, 5)])),
        (server("ruff"), Some(vec![named("main", 1, 5), named("helper", 20, 5)])),
    ];

    assert_eq!(
        merged(&answers),
        Some(vec![named("main", 1, 5), named("helper", 9, 5), named("helper", 20, 5)]),
        "the same name elsewhere is another symbol"
    );
}

#[test]
fn a_symbol_placed_at_its_name_and_at_its_declaration_is_one_symbol() {
    // A tree answer names the line `def main` is on; a flat one the decorator above it.
    let answers = [
        (server("pyright"), Some(vec![declared("main", 2, 5, 1..=4)])),
        (server("jedi"), Some(vec![declared("main", 1, 1, 1..=4)])),
    ];

    assert_eq!(merged(&answers), Some(vec![declared("main", 2, 5, 1..=4)]));
}

#[test]
fn one_server_naming_the_same_thing_inside_itself_keeps_both() {
    let answers = [(
        server("pyright"),
        Some(vec![declared("parse", 1, 7, 1..=9), declared("parse", 3, 9, 3..=5)]),
    )];

    assert_eq!(merged(&answers).map(|symbols| symbols.len()), Some(2));
}

#[test]
fn a_symbol_inside_one_of_the_same_name_survives_a_server_that_named_only_the_outer() {
    let answers = [
        (server("pyright"), Some(vec![declared("parse", 1, 5, 1..=9)])),
        (
            server("jedi"),
            Some(vec![declared("parse", 1, 5, 1..=9), declared("parse", 3, 9, 3..=5)]),
        ),
    ];

    assert_eq!(
        merged(&answers),
        Some(vec![declared("parse", 1, 5, 1..=9), declared("parse", 3, 9, 3..=5)])
    );
}

#[test]
fn merged_symbols_are_in_the_order_the_file_reads_in() {
    let answers = [
        (server("pyright"), Some(vec![named("helper", 9, 5)])),
        (server("ruff"), Some(vec![named("main", 1, 5)])),
    ];

    assert_eq!(merged(&answers), Some(vec![named("main", 1, 5), named("helper", 9, 5)]));
}

#[test]
fn answers_that_all_outlived_the_buffer_say_nothing() {
    let answers = [(server("pyright"), None), (server("ruff"), None)];

    assert_eq!(merged(&answers), None, "not \"nothing in this file\"");
}

#[test]
fn one_answer_read_before_the_buffer_closed_is_still_shown() {
    let answers = [(server("pyright"), None), (server("ruff"), Some(vec![named("main", 1, 5)]))];

    assert_eq!(merged(&answers), Some(vec![named("main", 1, 5)]));
}

#[test]
fn servers_that_all_failed_leave_the_failure_to_be_told() {
    assert_eq!(merged(&[]), Some(Vec::new()));
}

#[test]
fn a_tree_is_flattened_into_the_order_the_file_reads_in() {
    let result = json!([
        {
            "name": "inner", "kind": 2,
            "range": range(0, 0), "selectionRange": range(0, 8),
            "children": [{
                "name": "Config", "kind": 23,
                "range": range(1, 4), "selectionRange": range(1, 15),
                "children": [
                    { "name": "name", "kind": 8,
                      "range": range(2, 8), "selectionRange": range(2, 8) },
                ],
            }],
        },
        { "name": "main", "kind": 12, "range": range(9, 0), "selectionRange": range(9, 3) },
    ]);
    let rope = ascii();

    let symbols = in_document(result, Path::new("/w/src/main.rs"), rope.slice(..));

    assert_eq!(
        symbols.iter().map(|symbol| symbol.name.as_str()).collect::<Vec<_>>(),
        ["inner", "Config", "name", "main"]
    );
    assert_eq!(kind_label(symbols[1].kind), "struct");
    assert_eq!((symbols[1].line, symbols[1].column), (2, 16), "the name, not the whole item");
}

#[test]
fn a_malformed_node_does_not_cost_the_rest_of_the_file() {
    let result = json!([
        { "name": "first", "kind": 12, "range": range(0, 0), "selectionRange": range(0, 0) },
        {
            "name": "kind_is_not_a_number", "kind": "struct",
            "range": range(1, 0), "selectionRange": range(1, 0),
        },
        { "name": "no_selection_range", "kind": 12, "range": range(2, 0) },
        {
            "name": "parent", "kind": 2, "range": range(3, 0), "selectionRange": range(3, 0),
            "children": [
                { "name": "broken_child", "kind": 12 },
                {
                    "name": "good_child", "kind": 12,
                    "range": range(4, 0), "selectionRange": range(4, 0),
                },
            ],
        },
    ]);
    let rope = ascii();

    let symbols = in_document(result, Path::new("/w/a.rs"), rope.slice(..));

    assert_eq!(
        symbols.iter().map(|symbol| symbol.name.as_str()).collect::<Vec<_>>(),
        ["first", "parent", "good_child"],
        "a bad node costs itself, and a bad child does not cost its parent"
    );
}

#[test]
fn a_document_column_is_converted_against_the_file() {
    let rope = Rope::from_str("let 🦀_count = 1;\n");
    // "let " is four units and the crab is two, so the underscore is unit 6 and char 5.
    let result = json!([
        { "name": "_count", "kind": 13, "range": range(0, 0), "selectionRange": range(0, 6) },
    ]);

    let symbols = in_document(result, Path::new("/w/a.rs"), rope.slice(..));

    assert_eq!(symbols[0].column, 6, "the column the editor counts, not the one on the wire");
}

#[test]
fn a_document_row_is_located_by_line_alone() {
    let result = json!([
        { "name": "main", "kind": 12, "range": range(9, 0), "selectionRange": range(9, 3) },
    ]);
    let rope = ascii();

    let symbols = in_document(result, Path::new("/w/src/main.rs"), rope.slice(..));

    assert_eq!(symbols[0].location(), "10");
    assert_eq!(symbols[0].filter_text(), "main", "the name is the whole of what is worth matching");
}

#[test]
fn the_flat_shape_is_read_too() {
    let result = json!([{
        "name": "main",
        "kind": 12,
        "location": { "uri": "file:///w/src/main.rs", "range": range(9, 3) },
    }]);
    let rope = ascii();

    let symbols = in_document(result, Path::new("/w/src/main.rs"), rope.slice(..));

    assert_eq!(symbols.len(), 1);
    assert_eq!(symbols[0].name, "main");
    assert_eq!(symbols[0].location(), "10", "still located by line: it is still one file");
}

#[test]
fn a_workspace_row_says_which_file_it_is_in() {
    let result = json!([{
        "name": "Config",
        "kind": 23,
        "location": { "uri": "file:///w/src/inner.rs", "range": range(1, 15) },
    }]);

    let symbols = relative_to(Path::new("/w"), in_workspace(result));

    assert_eq!(symbols[0].location(), "src/inner.rs:2");
    assert_eq!(symbols[0].filter_text(), "Config src/inner.rs", "the file is worth matching too");
}

#[test]
fn a_symbol_that_will_not_say_where_it_is_is_dropped() {
    let result = json!([
        { "name": "Lazy", "kind": 23, "location": { "uri": "file:///w/a.rs" } },
        {
            "name": "Config", "kind": 23,
            "location": { "uri": "file:///w/b.rs", "range": range(1, 0) },
        },
    ]);

    let symbols = in_workspace(result);

    assert_eq!(symbols.len(), 1);
    assert_eq!(symbols[0].name, "Config");
}

#[test]
fn a_symbol_outside_the_filesystem_is_ignored() {
    let result = json!([
        { "name": "x", "kind": 13, "location": { "uri": "untitled:1", "range": range(0, 0) } },
    ]);

    assert!(in_workspace(result).is_empty());
}

#[test]
fn a_symbol_outside_the_workspace_keeps_its_whole_path() {
    let result = json!([{
        "name": "spawn",
        "kind": 12,
        "location": { "uri": "file:///deps/tokio/lib.rs", "range": range(4, 0) },
    }]);

    let symbols = relative_to(Path::new("/w"), in_workspace(result));

    assert_eq!(symbols[0].location(), "/deps/tokio/lib.rs:5");
}

#[test]
fn nothing_found_is_not_a_failure() {
    let rope = ascii();

    assert!(in_document(Value::Null, Path::new("/w/a.rs"), rope.slice(..)).is_empty());
    assert!(in_workspace(json!([])).is_empty());
}

#[test]
fn an_unknown_kind_does_not_lose_the_symbol() {
    let result = json!([
        { "name": "odd", "kind": 99, "location": { "uri": "file:///w/a.rs",
          "range": range(0, 0) } },
    ]);

    let symbols = in_workspace(result);

    assert_eq!(symbols.len(), 1);
    assert_eq!(kind_label(symbols[0].kind), "");
}
