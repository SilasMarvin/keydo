//! Putting a [`WorkspaceEdit`](crate::workspace::WorkspaceEdit) into the files it names.
//!
//! A rename reaches files nothing has open, which splits the work in two. A file with a buffer
//! is edited through the editor showing it, so it joins that buffer's undo history and the
//! cursor moves with the text. A file without one is read, rewritten and saved, because keydo
//! has no way to show the user a modified buffer they never opened — there is no buffer list to
//! find it in, so leaving it unsaved would be leaving it lost.

use std::path::Path;

use keydo_core::action::KeydoAction;
use keydo_core::action::WidgetActionOutcome;
use keydo_core::action::WidgetActionResult;
use keydo_core::action::WidgetTarget;
use keydo_core::buffer::core::BufferSource;
use keydo_core::context::ExecutionContext;
// The derive expands to `clap::` paths, so the crate has to be nameable here.
use keydo_core::plugin::deps::anyhow;
use keydo_core::plugin::deps::clap;
use keydo_core::tui::widget::WidgetId;
use keydo_core::tui::widget::editor::Editor;
use ropey::Rope;
use serde::Deserialize;
use serde::Serialize;

use crate::format;
use crate::format::TextEdit;

/// The text `edits` produce, or `None` if any of them names a position the text does not have.
///
/// All or nothing, for the same reason formatting is: a rename that lands in three of the five
/// places a symbol appears leaves code that does not build and no record of what was missed.
pub fn edited_text(text: &str, edits: &[TextEdit]) -> Option<String> {
    let rope = Rope::from_str(text);
    let changes = format::changes(rope.slice(..), edits)?;
    let mut edited = rope.clone();
    // Back to front: an edit applied at the end cannot move the offsets of one before it.
    for (start, end, replacement) in changes.into_iter().rev() {
        edited.remove(start..end);
        if let Some(replacement) = replacement {
            edited.insert(start, &replacement);
        }
    }
    Some(edited.to_string())
}

/// Rewrites a file nothing has open.
pub fn apply_to_file(path: &Path, edits: &[TextEdit]) -> anyhow::Result<()> {
    let text = std::fs::read_to_string(path)
        .map_err(|err| anyhow::anyhow!("could not read {}: {err}", path.display()))?;
    let edited = edited_text(&text, edits)
        .ok_or_else(|| anyhow::anyhow!("the server's edits do not fit {}", path.display()))?;
    if edited == text {
        return Ok(());
    }
    std::fs::write(path, edited)
        .map_err(|err| anyhow::anyhow!("could not write {}: {err}", path.display()))?;
    Ok(())
}

/// Applies one file's edits to whichever editor is showing it.
///
/// Sent to every window, because a plugin handler has no window of its own and the buffer for
/// a path may be in any of them — or in none, in which case each editor sees a path that is
/// not its own and does nothing.
pub struct ApplyEdits;

#[derive(Debug, Clone, clap::Parser, Serialize, Deserialize)]
pub struct ApplyEditsArgs {
    /// The file these edits belong to. An editor showing anything else ignores them.
    pub path: String,
    /// JSON, because action params travel as a command line and a `TextEdit[]` has no sensible
    /// flag spelling.
    pub edits: String,
}

impl KeydoAction for ApplyEdits {
    const ID: &'static str = "keydo_lsp.apply_edits";
    const TITLE: &'static str = "Apply Workspace Edits";
    const DESCRIPTION: &'static str =
        "Apply a language server's edits to the editor showing a file.";
    const CATEGORY: &'static str = "LSP";
    const SEARCHABLE: bool = false;
    type Params = keydo_core::action::ParsedActionParams<ApplyEditsArgs>;
    type Target = WidgetTarget<Editor>;
}

keydo_core::register_widget_action_in!(ApplyEdits, *, apply_edits);

fn apply_edits(
    editor: &mut Editor,
    _widget_id: WidgetId,
    payload: &keydo_core::action::ParsedActionParams<ApplyEditsArgs>,
    ctx: &mut dyn ExecutionContext,
) -> WidgetActionResult<Editor> {
    let edits: Vec<TextEdit> = serde_json::from_str(&payload.params.edits).unwrap_or_default();
    if edits.is_empty() {
        return Ok(WidgetActionOutcome::Done);
    }
    // Built under a read lock and applied after it drops: `apply_change` takes a write lock.
    let txn = {
        let guard = editor.document.buffer.read();
        let BufferSource::File { path, .. } = &guard.source else {
            return Ok(WidgetActionOutcome::Done);
        };
        if path != Path::new(&payload.params.path) {
            return Ok(WidgetActionOutcome::Done);
        }
        let Some(changes) = format::changes(guard.rope.slice(..), &edits) else {
            tracing::warn!(path = %path.display(), "the server's edits do not fit the buffer");
            return Ok(WidgetActionOutcome::Done);
        };
        keydo_core::transaction::Transaction::change(&guard.rope, changes.into_iter())
    };
    editor.apply_change(txn, false, ctx.runtime());
    Ok(WidgetActionOutcome::Done)
}

/// Creates a file the server asked for.
///
/// An existing file is left alone unless the server explicitly said to overwrite it. The
/// specification leaves the neither-flag case open, and of the two readings, not destroying
/// something the user has is the one that cannot lose work.
pub fn create(path: &Path, overwrite: bool, ignore_if_exists: bool) -> anyhow::Result<()> {
    if path.exists() && !overwrite {
        if !ignore_if_exists {
            tracing::debug!(path = %path.display(), "not overwriting a file that is already there");
        }
        return Ok(());
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|err| anyhow::anyhow!("could not make {}: {err}", parent.display()))?;
    }
    std::fs::write(path, "")
        .map_err(|err| anyhow::anyhow!("could not create {}: {err}", path.display()))
}

/// Moves a file. This is what renaming a Rust module actually is.
pub fn rename(
    from: &Path,
    to: &Path,
    overwrite: bool,
    ignore_if_exists: bool,
) -> anyhow::Result<()> {
    if to.exists() && !overwrite {
        if ignore_if_exists {
            return Ok(());
        }
        anyhow::bail!("{} is already there", to.display());
    }
    if let Some(parent) = to.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|err| anyhow::anyhow!("could not make {}: {err}", parent.display()))?;
    }
    std::fs::rename(from, to).map_err(|err| {
        anyhow::anyhow!("could not move {} to {}: {err}", from.display(), to.display())
    })
}

/// Deletes a file or, when the server says so, a directory.
pub fn delete(path: &Path, recursive: bool, ignore_if_not_exists: bool) -> anyhow::Result<()> {
    if !path.exists() {
        if ignore_if_not_exists {
            return Ok(());
        }
        anyhow::bail!("{} is not there", path.display());
    }
    let result = if path.is_dir() && recursive {
        std::fs::remove_dir_all(path)
    } else {
        std::fs::remove_file(path)
    };
    result.map_err(|err| anyhow::anyhow!("could not delete {}: {err}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::position::Position;
    use crate::position::Range;

    fn edit(line: usize, from: usize, to: usize, text: &str) -> TextEdit {
        TextEdit {
            range: Range {
                start: Position { line, character: from },
                end: Position { line, character: to },
            },
            new_text: text.to_string(),
        }
    }

    #[test]
    fn one_edit_replaces_its_range() {
        let edited = edited_text("let count = 1;\n", &[edit(0, 4, 9, "total")]).expect("fits");
        assert_eq!(edited, "let total = 1;\n");
    }

    /// The offsets are all against the original text, so applying an early one must not shift
    /// the later ones out from under themselves.
    #[test]
    fn several_edits_all_land_where_they_were_measured() {
        let text = "a a a\n";
        let edits = vec![edit(0, 0, 1, "one"), edit(0, 2, 3, "two"), edit(0, 4, 5, "three")];

        assert_eq!(edited_text(text, &edits).expect("fits"), "one two three\n");
    }

    /// A rename is a set. Landing some of it leaves code that does not build.
    #[test]
    fn one_impossible_edit_refuses_the_whole_file() {
        let text = "short\n";

        assert_eq!(edited_text(text, &[edit(0, 0, 1, "x"), edit(99, 0, 1, "?")]), None);
    }

    #[test]
    fn an_edit_across_lines_is_applied_whole() {
        let text = "fn a(\n) {}\n";
        assert_eq!(
            edited_text(
                text,
                &[TextEdit {
                    range: Range {
                        start: Position { line: 0, character: 5 },
                        end: Position { line: 1, character: 0 },
                    },
                    new_text: String::new(),
                }]
            )
            .expect("fits"),
            "fn a() {}\n"
        );
    }

    #[test]
    fn a_file_on_disk_is_rewritten_in_place() {
        let dir = std::env::temp_dir().join(format!("keydo-apply-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let path = dir.join("closed.rs");
        std::fs::write(&path, "let count = 1;\n").expect("write");

        apply_to_file(&path, &[edit(0, 4, 9, "total")]).expect("applied");

        assert_eq!(std::fs::read_to_string(&path).expect("read"), "let total = 1;\n");
        std::fs::remove_dir_all(&dir).ok();
    }

    fn scratch(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "keydo-ops-{}-{name}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(&dir).expect("temp dir");
        dir
    }

    /// Renaming a Rust module is a move of its file. This is the operation that made the
    /// difference between rename working and the server refusing it outright.
    #[test]
    fn a_rename_moves_the_file() {
        let dir = scratch("rename");
        let from = dir.join("idle.rs");
        let to = dir.join("clock.rs");
        std::fs::write(&from, "pub struct Idle;\n").expect("write");

        rename(&from, &to, false, false).expect("moved");

        assert!(!from.exists(), "the old name is gone");
        assert_eq!(std::fs::read_to_string(&to).expect("read"), "pub struct Idle;\n");
        std::fs::remove_dir_all(&dir).ok();
    }

    /// Moving onto a file that is already there would destroy it, and the server has to say
    /// so explicitly before that happens.
    #[test]
    fn a_rename_refuses_to_clobber_unless_told_to() {
        let dir = scratch("clobber");
        let from = dir.join("a.rs");
        let to = dir.join("b.rs");
        std::fs::write(&from, "from\n").expect("write");
        std::fs::write(&to, "keep me\n").expect("write");

        let refused = rename(&from, &to, false, false);

        assert!(refused.is_err(), "the target is already there");
        assert_eq!(std::fs::read_to_string(&to).expect("read"), "keep me\n");

        rename(&from, &to, true, false).expect("overwrite was asked for");
        assert_eq!(std::fs::read_to_string(&to).expect("read"), "from\n");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_rename_into_a_directory_that_does_not_exist_makes_it() {
        let dir = scratch("nested");
        let from = dir.join("a.rs");
        let to = dir.join("deep/inside/b.rs");
        std::fs::write(&from, "x\n").expect("write");

        rename(&from, &to, false, false).expect("moved");

        assert!(to.exists());
        std::fs::remove_dir_all(&dir).ok();
    }

    /// The specification leaves the neither-flag case open. Of the two readings, the one that
    /// cannot lose the user's work is the one to take.
    #[test]
    fn a_create_leaves_an_existing_file_alone() {
        let dir = scratch("create");
        let path = dir.join("there.rs");
        std::fs::write(&path, "mine\n").expect("write");

        create(&path, false, false).expect("no-op");

        assert_eq!(std::fs::read_to_string(&path).expect("read"), "mine\n");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_create_makes_an_empty_file_when_there_is_none() {
        let dir = scratch("create-new");
        let path = dir.join("new.rs");

        create(&path, false, false).expect("created");

        assert_eq!(std::fs::read_to_string(&path).expect("read"), "");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_delete_of_something_absent_is_an_error_unless_forgiven() {
        let dir = scratch("delete");
        let path = dir.join("gone.rs");

        assert!(delete(&path, false, false).is_err(), "nothing to delete");
        delete(&path, false, true).expect("forgiven");
        std::fs::remove_dir_all(&dir).ok();
    }

    /// The file is left alone rather than truncated when the edits cannot be placed.
    #[test]
    fn a_file_whose_edits_do_not_fit_is_left_untouched() {
        let dir = std::env::temp_dir().join(format!("keydo-apply-bad-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let path = dir.join("closed.rs");
        std::fs::write(&path, "short\n").expect("write");

        let refused = apply_to_file(&path, &[edit(99, 0, 1, "?")]);

        assert!(refused.is_err(), "the edits do not fit");
        assert_eq!(std::fs::read_to_string(&path).expect("read"), "short\n");
        std::fs::remove_dir_all(&dir).ok();
    }
}
