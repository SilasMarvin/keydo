//! A `WorkspaceEdit`: changes to several files at once, some of which are not open.

use std::path::PathBuf;

use serde::Deserialize;
use serde_json::Value;

use crate::wire::position::TextEdit;
use crate::wire::uri;

/// One thing to do, in the order the server asked for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Change {
    Edits { path: PathBuf, version: Option<i64>, edits: Vec<TextEdit> },
    Create { path: PathBuf, overwrite: bool, ignore_if_exists: bool },
    Rename { from: PathBuf, to: PathBuf, overwrite: bool, ignore_if_exists: bool },
    Delete { path: PathBuf, recursive: bool, ignore_if_not_exists: bool },
}

/// Everything a server wants done, in order.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct WorkspaceEdit {
    pub changes: Vec<Change>,
}

/// Why a `WorkspaceEdit` could not be used. One unusable change refuses the whole edit.
#[derive(Debug, PartialEq, Eq)]
pub enum Unusable {
    /// A `file://` URI that is not a path we can open, or some other scheme entirely.
    NotAFile(String),
    /// A change this client could not read, or one that named nothing to change.
    Unreadable(&'static str),
}

impl std::fmt::Display for Unusable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotAFile(uri) => {
                write!(f, "the server named something that is not a file: {uri}")
            }
            Self::Unreadable(what) => write!(f, "the server sent {what}"),
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DocumentChange {
    /// Present on the file operations; absent on a `TextDocumentEdit`.
    #[serde(default)]
    kind: Option<String>,
    #[serde(default)]
    text_document: Option<VersionedDocument>,
    #[serde(default)]
    edits: Vec<Value>,
    #[serde(default)]
    uri: Option<String>,
    #[serde(default)]
    old_uri: Option<String>,
    #[serde(default)]
    new_uri: Option<String>,
    #[serde(default)]
    options: Option<FileOptions>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct VersionedDocument {
    uri: String,
    /// `null` when the server means the file on disk.
    #[serde(default)]
    version: Option<i64>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct FileOptions {
    #[serde(default)]
    overwrite: bool,
    #[serde(default)]
    ignore_if_exists: bool,
    #[serde(default)]
    recursive: bool,
    #[serde(default)]
    ignore_if_not_exists: bool,
}

impl WorkspaceEdit {
    /// Reads whichever spelling the server used. `documentChanges` wins when both are present.
    pub fn from_wire(result: &Value) -> Result<Self, Unusable> {
        if let Some(changes) = result.get("documentChanges").and_then(Value::as_array) {
            return Self::from_document_changes(changes);
        }
        let Some(changes) = result.get("changes").and_then(Value::as_object) else {
            return Ok(Self::default());
        };
        // A map has no order of its own, so sort by path.
        let mut paths: Vec<(PathBuf, Vec<TextEdit>)> = Vec::with_capacity(changes.len());
        for (raw_uri, edits) in changes {
            let path = uri::to_path(raw_uri).ok_or_else(|| Unusable::NotAFile(raw_uri.clone()))?;
            paths.push((path, text_edits(edits.as_array().map_or(&[], Vec::as_slice))?));
        }
        paths.sort_by(|left, right| left.0.cmp(&right.0));
        Ok(Self {
            changes: paths
                .into_iter()
                .map(|(path, edits)| Change::Edits { path, version: None, edits })
                .collect(),
        })
    }

    fn from_document_changes(changes: &[Value]) -> Result<Self, Unusable> {
        let mut out = Vec::with_capacity(changes.len());
        for change in changes {
            let change = DocumentChange::deserialize(change)
                .map_err(|_| Unusable::Unreadable("a malformed document change"))?;
            let options = change.options.unwrap_or_default();
            let path = |raw: Option<String>| {
                let raw = raw.ok_or(Unusable::Unreadable("a change with no uri"))?;
                uri::to_path(&raw).ok_or(Unusable::NotAFile(raw))
            };
            out.push(match change.kind.as_deref() {
                Some("create") => Change::Create {
                    path: path(change.uri)?,
                    overwrite: options.overwrite,
                    ignore_if_exists: options.ignore_if_exists,
                },
                Some("rename") => Change::Rename {
                    from: path(change.old_uri)?,
                    to: path(change.new_uri)?,
                    overwrite: options.overwrite,
                    ignore_if_exists: options.ignore_if_exists,
                },
                Some("delete") => Change::Delete {
                    path: path(change.uri)?,
                    recursive: options.recursive,
                    ignore_if_not_exists: options.ignore_if_not_exists,
                },
                // A `TextDocumentEdit` names no kind.
                _ => {
                    let document = change
                        .text_document
                        .ok_or(Unusable::Unreadable("a change naming no document"))?;
                    let path = uri::to_path(&document.uri)
                        .ok_or_else(|| Unusable::NotAFile(document.uri.clone()))?;
                    Change::Edits {
                        path,
                        version: document.version,
                        edits: text_edits(&change.edits)?,
                    }
                }
            });
        }
        Ok(Self { changes: out })
    }

    pub fn is_empty(&self) -> bool {
        self.changes.is_empty()
    }
}

/// Every one of `items` as a `TextEdit`; one that does not parse refuses them all.
pub(crate) fn text_edits(items: &[Value]) -> Result<Vec<TextEdit>, Unusable> {
    items
        .iter()
        .map(|item| {
            TextEdit::deserialize(item)
                .map_err(|_| Unusable::Unreadable("an edit keydo could not read"))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::wire::position::Position;
    use crate::wire::position::Range;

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
                Change::Edits { path, edits, .. } if path == &PathBuf::from(want) => {
                    Some(&edits[..])
                }
                _ => None,
            })
            .expect("edits for that file")
    }

    #[test]
    fn the_flat_changes_map_is_read() {
        let wire = json!({ "changes": { "file:///w/a.rs": [edit(0, 3, 6, "renamed")] } });

        let parsed = WorkspaceEdit::from_wire(&wire).expect("usable");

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

        let parsed = WorkspaceEdit::from_wire(&wire).expect("usable");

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

        let parsed = WorkspaceEdit::from_wire(&wire).expect("usable");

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

        let parsed = WorkspaceEdit::from_wire(&wire).expect("usable");

        assert_eq!(parsed.changes.len(), 1);
        assert!(!edits_for(&parsed, "/w/new.rs").is_empty());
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

        let parsed = WorkspaceEdit::from_wire(&wire).expect("usable");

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

        let parsed = WorkspaceEdit::from_wire(&wire).expect("usable");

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

        let parsed = WorkspaceEdit::from_wire(&wire).expect("usable");

        assert_eq!(parsed.changes.len(), 2, "kept apart here, and gathered when they are applied");
    }

    #[test]
    fn one_unreadable_edit_refuses_the_whole_edit() {
        let mut unreadable = edit(0, 0, 1, "fn a() {}");
        unreadable["newText"] = Value::Null;
        let wire = json!({ "changes": { "file:///w/a.rs": [unreadable, edit(1, 0, 1, "fine")] } });

        let refused = WorkspaceEdit::from_wire(&wire).expect_err("unreadable");

        assert_eq!(refused, Unusable::Unreadable("an edit keydo could not read"));
        assert_eq!(refused.to_string(), "the server sent an edit keydo could not read");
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

        let refused = WorkspaceEdit::from_wire(&wire).expect_err("unreadable");

        assert_eq!(refused, Unusable::Unreadable("an edit keydo could not read"));
    }

    #[test]
    fn an_empty_answer_is_no_changes_rather_than_an_error() {
        assert!(WorkspaceEdit::from_wire(&Value::Null).expect("usable").is_empty());
    }

    #[test]
    fn a_uri_that_is_not_a_file_is_refused() {
        let wire = json!({ "changes": { "untitled:Untitled-1": [edit(0, 0, 1, "x")] } });

        let refused = WorkspaceEdit::from_wire(&wire).expect_err("not a file");

        assert_eq!(refused, Unusable::NotAFile("untitled:Untitled-1".into()));
        assert_eq!(
            refused.to_string(),
            "the server named something that is not a file: untitled:Untitled-1"
        );
    }

    #[test]
    fn a_change_that_cannot_be_read_says_so_in_its_own_words() {
        let wire = json!({ "documentChanges": [{ "kind": "rename", "oldUri": 7 }] });

        let refused = WorkspaceEdit::from_wire(&wire).expect_err("unreadable");

        assert_eq!(refused.to_string(), "the server sent a malformed document change");
    }
}
