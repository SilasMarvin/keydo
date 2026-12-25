use gen_lsp_types::Position;
use gen_lsp_types::Range;
use serde_json::json;

use super::*;

fn edit(line: usize, from: usize, to: usize, text: &str) -> Value {
    json!({
        "range": {
            "start": { "line": line, "character": from },
            "end": { "line": line, "character": to },
        },
        "newText": text,
    })
}

fn edits_for<'a>(parsed: &'a WorkspaceEdit, want: &str) -> &'a [TextEdit] {
    parsed
        .changes
        .iter()
        .find_map(|change| match change {
            Change::Edits { path, edits, .. } if path == &PathBuf::from(want) => Some(&edits[..]),
            _ => None,
        })
        .expect("edits for that file")
}

#[test]
fn the_flat_changes_map_is_read() {
    let wire = json!({ "changes": { "file:///w/a.rs": [edit(0, 3, 6, "renamed")] } });

    let parsed = WorkspaceEdit::from_wire(wire).expect("usable");

    assert_eq!(edits_for(&parsed, "/w/a.rs")[0].new_text, "renamed");
}

#[test]
fn the_flat_map_is_ordered_by_path() {
    let wire = json!({
        "changes": {
            "file:///w/c.rs": [edit(0, 0, 1, "c")],
            "file:///w/a.rs": [edit(0, 0, 1, "a")],
            "file:///w/b.rs": [edit(0, 0, 1, "b")],
        }
    });

    let parsed = WorkspaceEdit::from_wire(wire).expect("usable");

    let paths: Vec<_> = parsed
        .changes
        .iter()
        .map(|change| match change {
            Change::Edits { path, .. } => path.clone(),
            other => panic!("expected edits, got {other:?}"),
        })
        .collect();
    assert_eq!(paths, ["/w/a.rs", "/w/b.rs", "/w/c.rs"].map(PathBuf::from));
}

#[test]
fn document_changes_are_read_too() {
    let wire = json!({
        "documentChanges": [
            {
                "textDocument": { "uri": "file:///w/a.rs", "version": 3 },
                "edits": [edit(0, 3, 6, "renamed")],
            },
            {
                "textDocument": { "uri": "file:///w/b.rs", "version": null },
                "edits": [edit(1, 0, 4, "on disk")],
            },
        ]
    });

    let parsed = WorkspaceEdit::from_wire(wire).expect("usable");

    let read: Vec<_> = parsed
        .changes
        .iter()
        .map(|change| match change {
            Change::Edits { path, version, edits } => {
                let texts: Vec<_> = edits.iter().map(|edit| edit.new_text.as_str()).collect();
                (path.clone(), *version, texts)
            }
            other => panic!("expected edits, got {other:?}"),
        })
        .collect();

    assert_eq!(
        read,
        vec![
            (PathBuf::from("/w/a.rs"), Some(3), vec!["renamed"]),
            // A null version means the file on disk, not version zero.
            (PathBuf::from("/w/b.rs"), None, vec!["on disk"]),
        ]
    );
}

#[test]
fn document_changes_win_when_both_are_sent() {
    let wire = json!({
        "changes": { "file:///w/old.rs": [edit(0, 0, 1, "x")] },
        "documentChanges": [{
            "textDocument": { "uri": "file:///w/new.rs", "version": 1 },
            "edits": [edit(0, 0, 1, "y")],
        }],
    });

    let parsed = WorkspaceEdit::from_wire(wire).expect("usable");

    assert_eq!(parsed.changes.len(), 1);
    assert!(!edits_for(&parsed, "/w/new.rs").is_empty());
}

#[test]
fn null_document_changes_leave_the_changes_to_act_on() {
    let wire = json!({
        "changes": { "file:///w/a.rs": [edit(0, 0, 1, "x")] },
        "documentChanges": null,
    });

    let parsed = WorkspaceEdit::from_wire(wire).expect("usable");

    assert_eq!(edits_for(&parsed, "/w/a.rs").len(), 1);
}

#[test]
fn a_module_rename_carries_a_file_rename_and_its_edits() {
    let wire = json!({
        "documentChanges": [
            {
                "textDocument": { "uri": "file:///w/lib.rs", "version": 1 },
                "edits": [edit(0, 8, 12, "clock")],
            },
            { "kind": "rename", "oldUri": "file:///w/idle.rs", "newUri": "file:///w/clock.rs" },
        ]
    });

    let parsed = WorkspaceEdit::from_wire(wire).expect("usable");

    assert_eq!(
        parsed.changes,
        vec![
            Change::Edits {
                path: PathBuf::from("/w/lib.rs"),
                version: Some(1),
                edits: vec![TextEdit {
                    range: Range {
                        start: Position { line: 0, character: 8 },
                        end: Position { line: 0, character: 12 },
                    },
                    new_text: "clock".to_string(),
                }],
            },
            Change::Rename {
                from: PathBuf::from("/w/idle.rs"),
                to: PathBuf::from("/w/clock.rs"),
                overwrite: false,
                ignore_if_exists: false,
            },
        ]
    );
}

#[test]
fn the_order_the_server_asked_for_is_kept() {
    let wire = json!({
        "documentChanges": [
            { "kind": "create", "uri": "file:///w/new.rs" },
            {
                "textDocument": { "uri": "file:///w/new.rs", "version": null },
                "edits": [edit(0, 0, 0, "fn a() {}")],
            },
            { "kind": "delete", "uri": "file:///w/old.rs", "options": { "recursive": true } },
        ]
    });

    let parsed = WorkspaceEdit::from_wire(wire).expect("usable");

    assert!(matches!(parsed.changes[0], Change::Create { .. }), "{:?}", parsed.changes[0]);
    assert!(matches!(parsed.changes[1], Change::Edits { .. }), "{:?}", parsed.changes[1]);
    assert_eq!(
        parsed.changes[2],
        Change::Delete {
            path: PathBuf::from("/w/old.rs"),
            recursive: true,
            ignore_if_not_exists: false,
        }
    );
}

#[test]
fn a_server_naming_the_same_file_twice_keeps_both_sets() {
    let wire = json!({
        "documentChanges": [
            {
                "textDocument": { "uri": "file:///w/a.rs", "version": 1 },
                "edits": [edit(0, 0, 1, "x")],
            },
            {
                "textDocument": { "uri": "file:///w/a.rs", "version": 1 },
                "edits": [edit(2, 0, 1, "y")],
            },
        ]
    });

    let parsed = WorkspaceEdit::from_wire(wire).expect("usable");

    assert_eq!(parsed.changes.len(), 2, "kept apart here, and gathered when they are applied");
}

#[test]
fn one_unreadable_edit_refuses_the_whole_edit() {
    let mut unreadable = edit(0, 0, 1, "fn a() {}");
    unreadable["newText"] = Value::Null;
    let wire = json!({ "changes": { "file:///w/a.rs": [unreadable, edit(1, 0, 1, "fine")] } });

    let refused = WorkspaceEdit::from_wire(wire).expect_err("unreadable");

    assert_eq!(refused, Unusable::Unreadable("a workspace edit Keydo could not read"));
    assert_eq!(refused.to_string(), "The server sent a workspace edit Keydo could not read");
}

#[test]
fn one_unreadable_edit_in_a_document_change_refuses_the_whole_edit() {
    let wire = json!({
        "documentChanges": [
            {
                "textDocument": { "uri": "file:///w/a.rs", "version": 1 },
                "edits": [edit(0, 0, 1, "x")],
            },
            {
                "textDocument": { "uri": "file:///w/b.rs", "version": 1 },
                "edits": [edit(0, 0, 1, "y"), { "range": 7, "newText": "z" }],
            },
        ]
    });

    let refused = WorkspaceEdit::from_wire(wire).expect_err("unreadable");

    assert_eq!(refused, Unusable::Unreadable("a workspace edit Keydo could not read"));
}

#[test]
fn an_empty_answer_is_no_changes_rather_than_an_error() {
    assert!(WorkspaceEdit::from_wire(Value::Null).expect("usable").is_empty());
}

#[test]
fn a_uri_that_is_not_a_file_is_refused() {
    let wire = json!({ "changes": { "untitled:Untitled-1": [edit(0, 0, 1, "x")] } });

    let refused = WorkspaceEdit::from_wire(wire).expect_err("not a file");

    assert_eq!(refused, Unusable::NotAFile("untitled:Untitled-1".into()));
    assert_eq!(
        refused.to_string(),
        "The server named something that is not a file: untitled:Untitled-1"
    );
}

#[test]
fn a_change_that_cannot_be_read_refuses_the_whole_edit() {
    let wire = json!({ "documentChanges": [{ "kind": "rename", "oldUri": 7 }] });

    let refused = WorkspaceEdit::from_wire(wire).expect_err("unreadable");

    assert_eq!(refused, Unusable::Unreadable("a workspace edit Keydo could not read"));
}

#[test]
fn what_keydo_does_not_act_on_cannot_refuse_an_edit() {
    let wire = json!({
        "changes": { "file:///w/old.rs": "not a list" },
        "documentChanges": [{
            "textDocument": { "uri": "file:///w/a.rs", "version": 1 },
            "edits": [edit(0, 3, 6, "renamed")],
        }],
        "changeAnnotations": { "rename": { "needsConfirmation": "no label" } },
    });

    let parsed = WorkspaceEdit::from_wire(wire).expect("usable");

    assert_eq!(edits_for(&parsed, "/w/a.rs")[0].new_text, "renamed");
}

#[test]
fn a_snippet_edit_is_refused() {
    let at = json!({ "line": 0, "character": 0 });
    let wire = json!({
        "documentChanges": [{
            "textDocument": { "uri": "file:///w/a.rs", "version": 1 },
            "edits": [{
                "range": { "start": at, "end": at },
                "snippet": { "kind": "snippet", "value": "fn ${1:name}() {}" },
            }],
        }],
    });

    let refused = WorkspaceEdit::from_wire(wire).expect_err("a snippet");

    assert_eq!(refused, Unusable::Unreadable("a snippet edit"));
}
