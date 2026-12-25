use serde_json::json;

use super::*;

fn location(uri: &str, line: usize, character: usize) -> Value {
    json!({
        "uri": uri,
        "range": {
            "start": { "line": line, "character": character },
            "end": { "line": line, "character": character + 4 },
        }
    })
}

#[test]
fn a_single_location_is_read() {
    let targets = all_targets(location("file:///w/a.rs", 41, 8));
    let target = targets.first().expect("a target");

    assert_eq!(target.path, PathBuf::from("/w/a.rs"));
    assert_eq!((target.line, target.column), (42, 9), "the wire is 0-based, the action is 1");
}

#[test]
fn every_location_is_kept_in_the_order_the_server_gave_them() {
    let many = json!([
        location("file:///w/a.rs", 0, 0),
        location("file:///w/b.rs", 7, 4),
        location("file:///w/c.rs", 2, 1),
    ]);

    let targets = all_targets(many);

    assert_eq!(
        targets.iter().map(|target| (target.line, target.column)).collect::<Vec<_>>(),
        [(1, 1), (8, 5), (3, 2)]
    );
}

#[test]
fn an_unusable_location_is_dropped_rather_than_losing_the_others() {
    let mixed = json!([
        location("file:///w/a.rs", 0, 0),
        location("untitled:scratch", 1, 0),
        location("file:///w/c.rs", 2, 0),
    ]);

    let targets = all_targets(mixed);

    assert_eq!(targets.len(), 2, "the two real files survived");
}

#[test]
fn a_malformed_element_is_dropped_rather_than_losing_the_others() {
    let mixed = json!([
        location("file:///w/a.rs", 0, 0),
        { "uri": "file:///w/b.rs" },
        { "uri": "file:///w/c.rs", "range": { "start": { "line": 1, "character": 0 } } },
        { "range": { "start": { "line": 1, "character": 0 },
                     "end": { "line": 1, "character": 1 } } },
        location("file:///w/d.rs", 2, 0),
    ]);

    let targets = all_targets(mixed);

    assert_eq!(
        targets.iter().map(|target| target.path.clone()).collect::<Vec<_>>(),
        [PathBuf::from("/w/a.rs"), PathBuf::from("/w/d.rs")]
    );
}

#[test]
fn a_mixed_array_keeps_both_shapes() {
    let mixed = json!([
        location("file:///w/a.rs", 0, 0),
        {
            "targetUri": "file:///w/b.rs",
            "targetRange": {
                "start": { "line": 3, "character": 0 },
                "end": { "line": 5, "character": 1 },
            },
            "targetSelectionRange": {
                "start": { "line": 3, "character": 2 },
                "end": { "line": 3, "character": 6 },
            },
        },
    ]);

    let targets = all_targets(mixed);

    assert_eq!(
        targets.iter().map(|target| (target.path.clone(), target.line)).collect::<Vec<_>>(),
        [(PathBuf::from("/w/a.rs"), 1), (PathBuf::from("/w/b.rs"), 4)]
    );
}

#[test]
fn every_location_link_is_kept_too() {
    let links = json!([
        {
            "targetUri": "file:///w/a.rs",
            "targetRange": {
                "start": { "line": 3, "character": 0 },
                "end": { "line": 5, "character": 1 },
            },
            "targetSelectionRange": {
                "start": { "line": 3, "character": 2 },
                "end": { "line": 3, "character": 6 },
            },
        },
        {
            "targetUri": "file:///w/b.rs",
            "targetRange": {
                "start": { "line": 9, "character": 0 },
                "end": { "line": 9, "character": 4 },
            },
            "targetSelectionRange": {
                "start": { "line": 9, "character": 0 },
                "end": { "line": 9, "character": 4 },
            },
        },
    ]);

    assert_eq!(all_targets(links).len(), 2);
}

#[test]
fn a_location_link_is_read_from_its_selection_range() {
    let result = json!([{
        "targetUri": "file:///w/c.rs",
        "targetRange": {
            "start": { "line": 0, "character": 0 },
            "end": { "line": 9, "character": 0 },
        },
        "targetSelectionRange": {
            "start": { "line": 3, "character": 7 },
            "end": { "line": 3, "character": 12 },
        },
    }]);

    let targets = all_targets(result);
    let target = targets.first().expect("a target");

    assert_eq!(target.path, PathBuf::from("/w/c.rs"));
    assert_eq!((target.line, target.column), (4, 8), "the selection range, not the whole item");
}

fn target(path: &str, line: usize, column: usize) -> Target {
    Target { path: PathBuf::from(path), line, column }
}

fn server(name: &str) -> ServerKey {
    ServerKey { name: name.into(), root: PathBuf::from("/w") }
}

#[test]
fn the_same_line_from_two_servers_is_one_place_to_jump_to() {
    let answers = [
        (server("pyright"), vec![target("/w/a.py", 3, 5)]),
        (server("ruff"), vec![target("/w/a.py", 3, 1)]),
    ];

    assert_eq!(merged(&answers), [target("/w/a.py", 3, 5)], "the first server's column");
}

#[test]
fn one_server_s_two_places_on_one_line_are_both_offered() {
    let answers = [
        (server("pyright"), vec![target("/w/a.py", 3, 5), target("/w/a.py", 3, 20)]),
        (server("ruff"), vec![target("/w/a.py", 3, 1)]),
    ];

    assert_eq!(
        merged(&answers),
        [target("/w/a.py", 3, 5), target("/w/a.py", 3, 20)],
        "a picker of both, and nothing from the second server"
    );
}

#[test]
fn two_different_places_from_two_servers_are_both_offered() {
    let answers = [
        (server("pyright"), vec![target("/w/a.py", 3, 5)]),
        (server("ruff"), vec![target("/w/b.py", 3, 5)]),
    ];

    assert_eq!(merged(&answers), [target("/w/a.py", 3, 5), target("/w/b.py", 3, 5)]);
}

#[test]
fn nothing_found_is_no_targets() {
    assert!(all_targets(Value::Null).is_empty());
    assert!(all_targets(json!([])).is_empty());
}
