//! A `WorkspaceEdit`: changes to several files at once, some of which are not open.
//!
//! Renames and code actions both answer with one. The protocol gives
//! two spellings — a flat `changes` map of text edits, and `documentChanges`, which can also
//! create, rename and delete files. Renaming a Rust module is a rename of its file, so the
//! file operations are not an optional extra: declining them makes the server refuse the whole
//! rename, and the error it gives blames the client.
//!
//! Order is part of the meaning. A rename followed by edits means the edits belong to the file
//! under its new name, so the changes are kept as a list rather than a map.

use std::path::PathBuf;

use serde::Deserialize;
use serde_json::Value;

use crate::apply::TextEdit;
use crate::uri;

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

/// Why a `WorkspaceEdit` could not be used. Refuses the whole edit: a rename that lands in four
/// files out of five is worse than one that does not happen.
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
    /// `null` when the server means the file on disk rather than a document it holds, which is
    /// its way of saying it has no version to give.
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
    /// Reads whichever spelling the server used. `documentChanges` wins when both are present,
    /// which is what the specification says.
    pub fn from_wire(result: &Value) -> Result<Self, Unusable> {
        if let Some(changes) = result.get("documentChanges").and_then(Value::as_array) {
            return Self::from_document_changes(changes);
        }
        let Some(changes) = result.get("changes").and_then(Value::as_object) else {
            return Ok(Self::default());
        };
        // A map has no order of its own; by path, so the same answer applies the same way
        // twice rather than however the hashing came out.
        let mut paths: Vec<(PathBuf, Vec<TextEdit>)> = Vec::with_capacity(changes.len());
        for (raw_uri, edits) in changes {
            let path = uri::to_path(raw_uri).ok_or_else(|| Unusable::NotAFile(raw_uri.clone()))?;
            paths.push((path, text_edits(edits)));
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
            let change: DocumentChange = serde_json::from_value(change.clone())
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
                        edits: text_edits(&Value::Array(change.edits)),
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

/// The `TextEdit`s in a value, ignoring anything that does not parse as one.
///
/// `AnnotatedTextEdit` adds a field and is otherwise a `TextEdit`, so it parses here too. A
/// `SnippetTextEdit` does not, and is skipped rather than pasted in with its `$1` placeholders
/// showing.
fn text_edits(value: &Value) -> Vec<TextEdit> {
    let Some(items) = value.as_array() else { return Vec::new() };
    items.iter().filter_map(|item| serde_json::from_value(item.clone()).ok()).collect()
}

#[cfg(test)]
mod tests {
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

    /// A map has no order of its own, so the same answer has to apply the same way twice
    /// rather than however the hashing came out.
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
                    "edits": [edit(1, 0, 4, "renamed")],
                },
            ]
        });

        let parsed = WorkspaceEdit::from_wire(&wire).expect("usable");

        assert_eq!(parsed.changes.len(), 2, "both files");
    }

    /// Both spellings can be present. The specification says the richer one wins, and taking
    /// the other would silently drop whatever only it expresses.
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

    /// Renaming a Rust module renames its file and rewrites the `mod` line that names it.
    /// This is the shape rust-analyzer sends, and refusing it is what made rename look broken.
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
                        range: crate::position::Range {
                            start: crate::position::Position { line: 0, character: 8 },
                            end: crate::position::Position { line: 0, character: 12 },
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

    /// A rename before edits means those edits belong to the file under its new name, so the
    /// list has to stay in the order it arrived.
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

    /// A snippet edit carries `$0` placeholders that only make sense to an editor that
    /// implements them. Pasting one in literally is worse than leaving it out.
    #[test]
    fn a_snippet_edit_is_skipped_rather_than_pasted_literally() {
        let mut snippet = edit(0, 0, 1, "fn $1() {}");
        snippet["insertTextFormat"] = json!(2);
        snippet["newText"] = Value::Null;
        let wire = json!({ "changes": { "file:///w/a.rs": [snippet, edit(1, 0, 1, "fine")] } });

        let parsed = WorkspaceEdit::from_wire(&wire).expect("usable");

        let edits = edits_for(&parsed, "/w/a.rs");
        assert_eq!(edits.len(), 1, "only the plain edit survived");
        assert_eq!(edits[0].new_text, "fine");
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

    /// The refusal is shown to the user as it reads, so a change the client could not make
    /// sense of has to say that rather than borrow the wording for a bad URI.
    #[test]
    fn a_change_that_cannot_be_read_says_so_in_its_own_words() {
        let wire = json!({ "documentChanges": [{ "kind": "rename", "oldUri": 7 }] });

        let refused = WorkspaceEdit::from_wire(&wire).expect_err("unreadable");

        assert_eq!(refused.to_string(), "the server sent a malformed document change");
    }
}
