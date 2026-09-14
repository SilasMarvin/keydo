//! A `WorkspaceEdit`: changes to several files at once, some of which are not open.
//!
//! Rename is the reason this exists, and code actions will be the second. The protocol gives
//! two spellings — a flat `changes` map, and `documentChanges`, which can also create, rename
//! and delete files. Only text edits are understood here: a server that wants to move files
//! around is refused whole rather than half-applied.

use std::collections::HashMap;
use std::path::PathBuf;

use serde::Deserialize;
use serde_json::Value;

use crate::format::TextEdit;
use crate::uri;

/// Text edits to apply, grouped by the file they belong to.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct WorkspaceEdit {
    pub files: HashMap<PathBuf, Vec<TextEdit>>,
}

/// Why a `WorkspaceEdit` could not be used. All of these refuse the whole edit: a rename that
/// lands in four files out of five is worse than one that does not happen.
#[derive(Debug, PartialEq, Eq)]
pub enum Unusable {
    /// `create`, `rename` or `delete` — real operations we do not perform yet, and silently
    /// skipping them would leave the code referring to files that were never moved.
    FileOperation(String),
    /// A `file://` URI that is not a path we can open, or some other scheme entirely.
    NotAFile(String),
}

impl std::fmt::Display for Unusable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::FileOperation(kind) => {
                write!(f, "the server wants to {kind} a file, which keydo cannot do yet")
            }
            Self::NotAFile(uri) => {
                write!(f, "the server named something that is not a file: {uri}")
            }
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DocumentChange {
    /// Present on a `TextDocumentEdit`; absent on the file operations, which carry `kind`.
    #[serde(default)]
    kind: Option<String>,
    #[serde(default)]
    text_document: Option<VersionedDocument>,
    #[serde(default)]
    edits: Vec<Value>,
}

#[derive(Deserialize)]
struct VersionedDocument {
    uri: String,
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
        let mut files = HashMap::new();
        for (raw_uri, edits) in changes {
            let path = uri::to_path(raw_uri).ok_or_else(|| Unusable::NotAFile(raw_uri.clone()))?;
            files.insert(path, text_edits(edits));
        }
        Ok(Self { files })
    }

    fn from_document_changes(changes: &[Value]) -> Result<Self, Unusable> {
        let mut files: HashMap<PathBuf, Vec<TextEdit>> = HashMap::new();
        for change in changes {
            let change: DocumentChange = serde_json::from_value(change.clone())
                .map_err(|_| Unusable::NotAFile("a malformed document change".to_string()))?;
            // A `TextDocumentEdit` has no `kind`; `create`, `rename` and `delete` do.
            if let Some(kind) = change.kind {
                return Err(Unusable::FileOperation(kind));
            }
            let Some(document) = change.text_document else {
                return Err(Unusable::NotAFile("a change naming no document".to_string()));
            };
            let path = uri::to_path(&document.uri)
                .ok_or_else(|| Unusable::NotAFile(document.uri.clone()))?;
            // A server may name the same file twice; the edits accumulate in arrival order,
            // and the caller sorts them together.
            files.entry(path).or_default().extend(text_edits(&Value::Array(change.edits)));
        }
        Ok(Self { files })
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

    #[test]
    fn the_flat_changes_map_is_read() {
        let wire = json!({ "changes": { "file:///w/a.rs": [edit(0, 3, 6, "renamed")] } });

        let parsed = WorkspaceEdit::from_wire(&wire).expect("usable");

        assert_eq!(parsed.files.len(), 1);
        assert_eq!(parsed.files[&PathBuf::from("/w/a.rs")].len(), 1);
        assert_eq!(parsed.files[&PathBuf::from("/w/a.rs")][0].new_text, "renamed");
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

        assert_eq!(parsed.files.len(), 2, "both files");
        assert!(parsed.files.contains_key(&PathBuf::from("/w/b.rs")));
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

        assert_eq!(parsed.files.keys().collect::<Vec<_>>(), [&PathBuf::from("/w/new.rs")]);
    }

    /// A rename that moves a file and rewrites its callers is one edit. Doing the rewrites and
    /// not the move leaves the code naming a file that was never created.
    #[test]
    fn a_file_operation_refuses_the_whole_edit() {
        let wire = json!({
            "documentChanges": [
                {
                    "textDocument": { "uri": "file:///w/a.rs", "version": 1 },
                    "edits": [edit(0, 0, 1, "x")],
                },
                { "kind": "rename", "oldUri": "file:///w/a.rs", "newUri": "file:///w/b.rs" },
            ]
        });

        let refused = WorkspaceEdit::from_wire(&wire).expect_err("cannot be applied");

        assert_eq!(refused, Unusable::FileOperation("rename".to_string()));
        assert!(refused.to_string().contains("rename"), "and says so: {refused}");
    }

    #[test]
    fn a_server_naming_the_same_file_twice_has_both_sets_kept() {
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

        assert_eq!(parsed.files[&PathBuf::from("/w/a.rs")].len(), 2);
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

        let edits = &parsed.files[&PathBuf::from("/w/a.rs")];
        assert_eq!(edits.len(), 1, "only the plain edit survived");
        assert_eq!(edits[0].new_text, "fine");
    }

    #[test]
    fn an_empty_answer_is_no_edits_rather_than_an_error() {
        assert_eq!(
            WorkspaceEdit::from_wire(&Value::Null).expect("usable"),
            WorkspaceEdit::default()
        );
    }

    #[test]
    fn a_uri_that_is_not_a_file_is_refused() {
        let wire = json!({ "changes": { "untitled:Untitled-1": [edit(0, 0, 1, "x")] } });

        let refused = WorkspaceEdit::from_wire(&wire).expect_err("not a file");

        assert!(matches!(refused, Unusable::NotAFile(_)), "{refused:?}");
    }
}
