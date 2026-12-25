//! A `WorkspaceEdit`: changes to several files at once, some of which are not open.

use std::path::PathBuf;

use gen_lsp_types::DocumentChange;
use gen_lsp_types::Edit;
use gen_lsp_types::TextEdit;
use gen_lsp_types::Uri;
use keydo_stdx::error::with_causes;
use serde::Deserialize;
use serde_json::Value;

use crate::wire::uri;

/// One thing to do, in the order the server asked for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Change {
    Edits { path: PathBuf, version: Option<i32>, edits: Vec<TextEdit> },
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
                write!(f, "The server named something that is not a file: {uri}")
            }
            Self::Unreadable(what) => write!(f, "The server sent {what}"),
        }
    }
}

impl WorkspaceEdit {
    /// Reads an edit as a server sent it, from only the parts acted on; nothing is no changes.
    pub fn from_wire(result: Value) -> Result<Self, Unusable> {
        let Value::Object(mut acted_on) = result else {
            return Ok(Self::default());
        };
        acted_on.remove("changeAnnotations");
        if acted_on.get("documentChanges").is_some_and(Value::is_array) {
            acted_on.remove("changes");
        }
        let edit =
            gen_lsp_types::WorkspaceEdit::deserialize(Value::Object(acted_on)).map_err(|err| {
                tracing::warn!("Could not read a workspace edit: {}", with_causes(&err));
                Unusable::Unreadable("a workspace edit Keydo could not read")
            })?;
        Self::from_protocol(edit)
    }

    /// The changes `edit` asks for, in order. `documentChanges` wins when both are present.
    fn from_protocol(edit: gen_lsp_types::WorkspaceEdit) -> Result<Self, Unusable> {
        if let Some(changes) = edit.document_changes {
            let changes = changes.into_iter().map(change).collect::<Result<_, _>>()?;
            return Ok(Self { changes });
        }
        let Some(changes) = edit.changes else {
            return Ok(Self::default());
        };
        let mut paths = changes
            .into_iter()
            .map(|(uri, edits)| Ok((path_of(uri)?, edits)))
            .collect::<Result<Vec<(PathBuf, Vec<TextEdit>)>, Unusable>>()?;
        // A map has no order of its own, so sort by path.
        paths.sort_by(|left, right| left.0.cmp(&right.0));
        Ok(Self {
            changes: paths
                .into_iter()
                .map(|(path, edits)| Change::Edits { path, version: None, edits })
                .collect(),
        })
    }

    pub fn is_empty(&self) -> bool {
        self.changes.is_empty()
    }
}

/// One change as this client models it.
fn change(change: DocumentChange) -> Result<Change, Unusable> {
    Ok(match change {
        DocumentChange::TextDocumentEdit(edit) => Change::Edits {
            path: path_of(edit.text_document.text_document_identifier.uri)?,
            // `null` when the server means the file on disk.
            version: edit.text_document.version,
            edits: edit.edits.into_iter().map(text_edit).collect::<Result<_, _>>()?,
        },
        DocumentChange::CreateFile(create) => {
            let options = create.options.unwrap_or_default();
            Change::Create {
                path: path_of(create.uri)?,
                overwrite: options.overwrite.unwrap_or(false),
                ignore_if_exists: options.ignore_if_exists.unwrap_or(false),
            }
        }
        DocumentChange::RenameFile(rename) => {
            let options = rename.options.unwrap_or_default();
            Change::Rename {
                from: path_of(rename.old_uri)?,
                to: path_of(rename.new_uri)?,
                overwrite: options.overwrite.unwrap_or(false),
                ignore_if_exists: options.ignore_if_exists.unwrap_or(false),
            }
        }
        DocumentChange::DeleteFile(delete) => {
            let options = delete.options.unwrap_or_default();
            Change::Delete {
                path: path_of(delete.uri)?,
                recursive: options.recursive.unwrap_or(false),
                ignore_if_not_exists: options.ignore_if_not_exists.unwrap_or(false),
            }
        }
    })
}

/// An edit as a plain replacement; an annotation only labels it.
fn text_edit(edit: Edit) -> Result<TextEdit, Unusable> {
    match edit {
        Edit::TextEdit(edit) => Ok(edit),
        Edit::AnnotatedTextEdit(edit) => Ok(edit.text_edit),
        // Never asked for: the client does not claim `snippetEditSupport`.
        Edit::SnippetTextEdit(_) => Err(Unusable::Unreadable("a snippet edit")),
    }
}

fn path_of(uri: Uri) -> Result<PathBuf, Unusable> {
    uri::to_path(&uri.0).ok_or(Unusable::NotAFile(uri.0))
}

#[cfg(test)]
mod tests;
