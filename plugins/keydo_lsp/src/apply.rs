//! Putting a [`WorkspaceEdit`](crate::workspace::WorkspaceEdit) into the files it names.
//!
//! A `TextEdit[]` is a set of replacements over the document *as the server last saw it*, all
//! stated in the original coordinates rather than applied in sequence. So they are converted
//! together against one rope, and refused outright if any of them does not fit or if the buffer
//! has moved on since the request went out — half of an edit is worse than none of it.
//!
//! A rename reaches files nothing has open, which splits the work in two. A file with a buffer
//! is edited through the editor showing it, so it joins that buffer's undo history and the
//! cursor moves with the text. A file without one is read, rewritten and saved, because keydo
//! has no way to show the user a modified buffer they never opened — there is no buffer list to
//! find it in, so leaving it unsaved would be leaving it lost.

use std::path::Path;
use std::path::PathBuf;

use keydo_core::Tendril;
use keydo_core::action::ActionRequest;
use keydo_core::action::KeydoAction;
use keydo_core::action::ParsedActionParams;
use keydo_core::action::WidgetActionOutcome;
use keydo_core::action::WidgetActionResult;
use keydo_core::action::WidgetTarget;
use keydo_core::buffer::BufferId;
use keydo_core::buffer::core::BufferSource;
use keydo_core::buffer::store::BufferStore;
use keydo_core::context::ExecutionContext;
use keydo_core::context::KeydoContext;
use keydo_core::line_ending::LineEnding;
use keydo_core::line_ending::NATIVE_LINE_ENDING;
use keydo_core::line_ending::auto_detect_line_ending;
use keydo_core::line_ending::normalize_line_endings;
use keydo_core::notification::Notification;
use keydo_core::notification::UserNotification;
// The derive expands to `clap::` paths, so the crate has to be nameable here.
use keydo_core::plugin::PluginResult;
use keydo_core::plugin::deps::anyhow;
use keydo_core::plugin::deps::clap;
use keydo_core::selection::Selection;
use keydo_core::transaction::Transaction;
use keydo_core::tui::widget::WidgetId;
use keydo_core::tui::widget::editor::Editor;
use ropey::Rope;
use ropey::RopeSlice;
use serde::Deserialize;
use serde::Serialize;

use crate::LspPlugin;
use crate::position;
use crate::server::Notice;
use crate::uri;
use crate::workspace::Change;
use crate::workspace::WorkspaceEdit;

/// One replacement, in the server's coordinates.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct TextEdit {
    pub(crate) range: position::Range,
    #[serde(rename = "newText")]
    pub(crate) new_text: String,
}

/// Turns server edits into char-range changes against `text`, in ascending order.
///
/// `None` if any edit names a position the text does not have, because an edit that applies
/// some of its parts and skips others leaves the file worse than it found it.
///
/// Replacement text is rewritten to `line_ending`. It comes from a server that has never been
/// told what this document uses, so a quickfix inserting a line into a CRLF file would
/// otherwise leave one LF line behind and turn the next save into a whole-file diff.
pub(crate) fn changes(
    text: RopeSlice,
    line_ending: LineEnding,
    edits: &[TextEdit],
) -> Option<Vec<(usize, usize, Option<Tendril>)>> {
    let mut changes: Vec<(usize, usize, Option<Tendril>)> = Vec::with_capacity(edits.len());
    for edit in edits {
        let range = position::range_to_chars(text, edit.range)?;
        let replacement = (!edit.new_text.is_empty())
            .then(|| Tendril::from(normalize_line_endings(&edit.new_text, line_ending).as_ref()));
        changes.push((range.start, range.end, replacement));
    }
    // The protocol says edits never overlap but does not say they arrive sorted, and a
    // changeset has to be built in document order.
    changes.sort_by_key(|(start, end, _)| (*start, *end));
    if changes.windows(2).any(|pair| pair[0].1 > pair[1].0) {
        tracing::warn!("refusing overlapping edits from the server");
        return None;
    }
    Some(changes)
}

/// The text `edits` produce, or `None` if any of them names a position the text does not have.
///
/// All or nothing, for the same reason formatting is: a rename that lands in three of the five
/// places a symbol appears leaves code that does not build and no record of what was missed.
fn edited_text(text: &str, edits: &[TextEdit]) -> Option<String> {
    let rope = Rope::from_str(text);
    let line_ending = auto_detect_line_ending(&rope).unwrap_or(NATIVE_LINE_ENDING);
    let changes = changes(rope.slice(..), line_ending, edits)?;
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
pub(crate) fn apply_to_file(path: &Path, edits: &[TextEdit]) -> anyhow::Result<()> {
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

/// One change list with each file's edits gathered into a single set.
///
/// A server may name the same file twice, and both sets are stated in the coordinates of the
/// document as it was — so applying one after the other measures the second against text the
/// first has already moved. Gathering them keeps a set a set, and leaves the overlap check in
/// [`changes`] to catch a server that contradicted itself.
///
/// Nothing is gathered across a create, rename or delete: that is where a path stops naming the
/// same file.
pub(crate) fn merged(changes: &[Change]) -> Vec<Change> {
    let flush = |gathered: &mut Vec<(PathBuf, Option<i64>, Vec<TextEdit>)>,
                 out: &mut Vec<Change>| {
        let gathered = std::mem::take(gathered);
        out.extend(gathered.into_iter().map(|(path, version, edits)| Change::Edits {
            path,
            version,
            edits,
        }));
    };

    let mut out: Vec<Change> = Vec::with_capacity(changes.len());
    // Each file's edits so far, in the order the files were first named.
    let mut gathered: Vec<(PathBuf, Option<i64>, Vec<TextEdit>)> = Vec::new();
    for change in changes {
        match change {
            Change::Edits { path, version, edits } => {
                match gathered.iter_mut().find(|(gathered, ..)| gathered == path) {
                    // The first version named wins: a server that gave one and then left it out
                    // is still talking about the document it opened with.
                    Some((_, held, all)) => {
                        *held = held.or(*version);
                        all.extend(edits.iter().cloned());
                    }
                    None => gathered.push((path.clone(), *version, edits.clone())),
                }
            }
            operation => {
                flush(&mut gathered, &mut out);
                out.push(operation.clone());
            }
        }
    }
    flush(&mut gathered, &mut out);
    out
}

/// An open buffer holding a file a server wants changed.
pub(crate) struct OpenBuffer {
    pub(crate) id: BufferId,
    /// The version it is at now, which is what edits naming no version of their own are
    /// measured against.
    pub(crate) epoch: u64,
}

/// Every open buffer holding `path`.
///
/// Asked of the buffer store rather than of the servers' own tracking: a buffer whose language
/// server never started is still a buffer, and a file rewritten on disk underneath one is a
/// file the next save puts back.
///
/// Paths are compared canonically. A path that reached a server has been through
/// `canonicalize` and a buffer's has not, so where `/tmp` is a symlink for `/private/tmp` the
/// two spellings of one file never match.
pub(crate) fn open_buffers(buffers: &BufferStore, path: &Path) -> Vec<OpenBuffer> {
    let wanted = canonical(path);
    buffers
        .values()
        .iter()
        .filter_map(|buffer| {
            let buffer = buffer.read();
            let BufferSource::File { path: open, .. } = &buffer.source else {
                return None;
            };
            (canonical(open) == wanted)
                .then(|| OpenBuffer { id: buffer.id, epoch: buffer.history.mutation_epoch() })
        })
        .collect()
}

/// `path` with its symlinks resolved, or as it stands when it names nothing on disk.
pub(crate) fn canonical(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| path.to_path_buf())
}

/// The buffer a request was sent from, and the version it was at when it went out.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Origin {
    pub(crate) buffer_id: BufferId,
    pub(crate) epoch: u64,
}

/// A server's answer, together with the buffer the question was asked from.
///
/// The origin's version is what makes a stale answer recognisable: the user typing while the
/// server worked leaves its edits describing text that is no longer there.
pub(crate) struct ResolvedEdit {
    pub(crate) edit: WorkspaceEdit,
    pub(crate) origin: Origin,
}

/// Applies one file's edits to the editor showing it.
///
/// Sent to every window, because a plugin handler has no window of its own and the buffer for
/// a file may be in any of them — or in several, in which case the first to apply moves the
/// buffer on and the rest see edits that are no longer about the text in front of them.
pub(crate) struct ApplyEdits;

#[derive(Debug, Clone, clap::Parser, Serialize, Deserialize)]
pub(crate) struct ApplyEditsArgs {
    /// The buffer these edits belong to. An editor showing anything else ignores them.
    pub(crate) buffer_id: BufferId,
    /// The version of that buffer the edits describe. Anything else and they are dropped:
    /// they are coordinates into text that no longer exists.
    pub(crate) base_epoch: u64,
    /// JSON, because action params travel as a command line and a `TextEdit[]` has no sensible
    /// flag spelling.
    pub(crate) edits: String,
}

impl KeydoAction for ApplyEdits {
    const ID: &'static str = "keydo_lsp.apply_edits";
    const TITLE: &'static str = "Apply Workspace Edits";
    const DESCRIPTION: &'static str =
        "Apply a language server's edits to the editor showing a file.";
    const CATEGORY: &'static str = "LSP";
    const SEARCHABLE: bool = false;
    type Params = ParsedActionParams<ApplyEditsArgs>;
    type Target = WidgetTarget<Editor>;
}

keydo_core::register_widget_action_in!(ApplyEdits, *, apply_edits);

/// The buffer a set of edits is being offered to.
struct Target<'a> {
    id: BufferId,
    /// The file it holds, so a refusal can say which one it is about.
    path: Option<&'a Path>,
    epoch: u64,
    rope: &'a Rope,
    line_ending: LineEnding,
    /// Where the primary cursor is, so a whole-document rewrite can put it back.
    cursor: usize,
}

impl Target<'_> {
    /// What to call this buffer when telling the user something about it.
    fn name(&self) -> String {
        self.path.map_or_else(|| "this buffer".to_string(), |path| path.display().to_string())
    }
}

/// What a buffer should do with a set of edits.
enum Planned {
    Apply(Transaction),
    /// Another buffer's edits, or ones measured against text this buffer has already moved
    /// past. Neither is a failure.
    Ignore,
    /// This buffer's edits, and they cannot be used. The message is for the user: a dropped
    /// edit is how a rename lands in three files out of five, and the same failure on a file
    /// nothing has open is reported.
    Refused(String),
}

fn plan(target: Target<'_>, args: &ApplyEditsArgs) -> Planned {
    if target.id != args.buffer_id {
        return Planned::Ignore;
    }
    if target.epoch != args.base_epoch {
        tracing::debug!(
            buffer = %target.name(),
            "dropping edits: the buffer moved on since they were measured"
        );
        return Planned::Ignore;
    }
    let edits: Vec<TextEdit> = match serde_json::from_str(&args.edits) {
        Ok(edits) => edits,
        Err(err) => {
            return Planned::Refused(format!(
                "could not read the edits for {}: {err}",
                target.name()
            ));
        }
    };
    if edits.is_empty() {
        return Planned::Ignore;
    }
    let Some(changes) = changes(target.rope.slice(..), target.line_ending, &edits) else {
        return Planned::Refused(format!("the server's edits do not fit {}", target.name()));
    };
    let restored = whole_document_cursor(target.rope, &changes, target.cursor);
    let txn = Transaction::change(target.rope, changes.into_iter());
    Planned::Apply(match restored {
        Some(cursor) => txn.with_selection(Selection::point(cursor)),
        None => txn,
    })
}

/// Where to put the cursor when one edit replaces the whole document, and `None` when the
/// changeset can carry it.
///
/// A changeset maps a position inside a replaced span to the boundary of what replaced it, so a
/// formatter that answers with a single edit covering the file — several do — would otherwise
/// throw the cursor to the top or the bottom of it. The same line and column in the new text is
/// the nearest thing to where the user was looking.
fn whole_document_cursor(
    rope: &Rope,
    changes: &[(usize, usize, Option<Tendril>)],
    cursor: usize,
) -> Option<usize> {
    let [(0, end, replacement)] = changes else {
        return None;
    };
    if *end != rope.len_chars() {
        return None;
    }
    let was = position::char_to_position(rope.slice(..), cursor);
    let replaced = Rope::from_str(replacement.as_deref().unwrap_or(""));
    let line = was.line.min(replaced.len_lines().saturating_sub(1));
    position::position_to_char(replaced.slice(..), position::Position { line, ..was })
}

fn apply_edits(
    editor: &mut Editor,
    _widget_id: WidgetId,
    payload: &ParsedActionParams<ApplyEditsArgs>,
    ctx: &mut dyn ExecutionContext,
) -> WidgetActionResult<Editor> {
    // Planned under a read lock and applied after it drops: `apply_change` takes a write lock.
    let planned = {
        let guard = editor.document.buffer.read();
        let path = match &guard.source {
            BufferSource::File { path, .. } => Some(path.as_path()),
            BufferSource::Memory { .. } => None,
        };
        let target = Target {
            id: guard.id,
            path,
            epoch: guard.history.mutation_epoch(),
            rope: &guard.rope,
            line_ending: guard.line_ending,
            cursor: editor.document.selection().primary().cursor(guard.rope.slice(..)),
        };
        plan(target, &payload.params)
    };
    match planned {
        Planned::Apply(txn) => {
            editor.apply_change(txn, false, ctx.runtime());
        }
        Planned::Ignore => {}
        Planned::Refused(message) => {
            tracing::warn!("{message}");
            ctx.dispatch().dispatch_event::<UserNotification>(Notification::error(message));
        }
    }
    Ok(WidgetActionOutcome::Done)
}

/// Creates a file the server asked for.
///
/// An existing file is left alone unless the server explicitly said to overwrite it. The
/// specification leaves the neither-flag case open, and of the two readings, not destroying
/// something the user has is the one that cannot lose work.
pub(crate) fn create(path: &Path, overwrite: bool, ignore_if_exists: bool) -> anyhow::Result<()> {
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
pub(crate) fn rename(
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
pub(crate) fn delete(
    path: &Path,
    recursive: bool,
    ignore_if_not_exists: bool,
) -> anyhow::Result<()> {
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

impl LspPlugin {
    /// Puts a `WorkspaceEdit` into every file it names. Shared by rename and code actions,
    /// which differ only in how the edit was arrived at.
    ///
    /// A file some buffer holds is edited through the editor showing it, so the change is
    /// undoable and the cursor moves with the text. A file nothing holds is rewritten on disk:
    /// there is no buffer list in keydo, so a modified buffer the user never opened would be a
    /// change they cannot see, review or save.
    pub(crate) fn apply_workspace_edit(
        &mut self,
        resolved: &ResolvedEdit,
        ctx: &mut dyn KeydoContext,
    ) -> PluginResult {
        let dispatch = ctx.dispatch().clone();
        let mut failed = Vec::new();
        // In the order the server asked for: a file rename followed by edits means those
        // edits belong to the file under its new name.
        let changes = merged(&resolved.edit.changes);
        for change in &changes {
            match change {
                Change::Edits { path, version, edits } => {
                    let open = open_buffers(ctx.buffers(), path);
                    if open.is_empty() {
                        if let Err(err) = apply_to_file(path, edits) {
                            failed.push(err.to_string());
                        }
                        continue;
                    }
                    let edits = serde_json::to_string(edits)?;
                    for buffer in open {
                        // A server that named a version was answering about that document, so
                        // that is what its edits are measured against. Without one, the buffer
                        // the question was asked from is measured as it was when we asked, and
                        // every other as it stands.
                        let base_epoch = match version.and_then(|v| u64::try_from(v).ok()) {
                            Some(version) => version,
                            None if buffer.id == resolved.origin.buffer_id => resolved.origin.epoch,
                            None => buffer.epoch,
                        };
                        // Said here rather than where the edits are dropped: the action goes
                        // to every window, and a buffer open in two of them would say it
                        // twice.
                        if buffer.epoch != base_epoch {
                            failed.push(format!(
                                "{} changed while the server worked, so its edits were dropped",
                                path.display()
                            ));
                            continue;
                        }
                        let request =
                            ActionRequest::typed_widget::<ApplyEdits, _>(ApplyEditsArgs {
                                buffer_id: buffer.id,
                                base_epoch,
                                edits: edits.clone(),
                            })?;
                        // Offered to every window; editors showing anything else ignore it.
                        if let Some(invocation) = request.resolve(ctx.action_registry())? {
                            for window_id in self.hover_panels.keys() {
                                dispatch.dispatch_action_to(*window_id, invocation.clone());
                            }
                        }
                    }
                }
                Change::Create { path, overwrite, ignore_if_exists } => {
                    if let Err(err) = create(path, *overwrite, *ignore_if_exists) {
                        failed.push(err.to_string());
                    }
                }
                Change::Rename { from, to, overwrite, ignore_if_exists } => {
                    // Resolved before the move, because afterwards there is nothing left at
                    // `from` to resolve — and the buffers holding it are tracked canonically.
                    let from = canonical(from);
                    match rename(&from, to, *overwrite, *ignore_if_exists) {
                        Ok(()) => self.retarget_buffers(&from, to, ctx.buffers()),
                        Err(err) => failed.push(err.to_string()),
                    }
                }
                Change::Delete { path, recursive, ignore_if_not_exists } => {
                    if let Err(err) = delete(path, *recursive, *ignore_if_not_exists) {
                        failed.push(err.to_string());
                    }
                }
            }
        }
        for failure in &failed {
            tracing::error!("workspace edit: {failure}");
        }
        if let Some(first) = failed.first() {
            dispatch.dispatch_event::<UserNotification>(Notification::error(first.clone()));
        }
        Ok(())
    }

    /// Points any buffer holding `from` at `to`, and tells the servers.
    ///
    /// A buffer whose file moved out from under it still writes to the old path on the next
    /// save, which would put the file back and leave two copies. The servers are told the old
    /// document closed and the new one opened, because to them a document is its URI.
    pub(crate) fn retarget_buffers(&mut self, from: &Path, to: &Path, buffers: &BufferStore) {
        // A buffer is tracked under the path it was opened at, which was canonicalized then;
        // `to` has just been created, so it can be resolved the same way now.
        let to = canonical(to);
        for buffer_id in self.buffers_for_path(from) {
            let Some(buffer) = buffers.get(buffer_id) else { continue };
            let (version, text) = {
                let mut guard = buffer.write();
                let BufferSource::File { load, .. } = &guard.source else { continue };
                guard.source = BufferSource::File { path: to.clone(), load: load.clone() };
                (guard.history.mutation_epoch() as i64, guard.rope.to_string())
            };
            let Some(tracked) = self.tracked.get_mut(&buffer_id) else { continue };
            let old_uri = std::mem::replace(&mut tracked.uri, uri::from_path(&to));
            let new_uri = tracked.uri.clone();
            let language_id = tracked.language_id.clone();
            tracked.path = to.clone();
            for attached in tracked.servers.clone() {
                self.servers.notify(
                    &attached.name,
                    &attached.root,
                    Notice::DidClose { uri: old_uri.clone() },
                );
                // To a server a document is its URI, so the file under its new name is one it
                // has never been told about — including by the diagnostics pull queued below.
                self.servers.notify(
                    &attached.name,
                    &attached.root,
                    Notice::DidOpen {
                        uri: new_uri.clone(),
                        language_id: language_id.clone(),
                        version,
                        text: text.clone(),
                    },
                );
            }
            self.diagnostics.due(buffer_id);
        }
    }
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
    fn edits_become_char_ranges_in_document_order() {
        let rope = Rope::from_str("fn  a() {}\nfn  b() {}\n");
        let out_of_order = vec![edit(1, 2, 4, " "), edit(0, 2, 4, " ")];

        let changes = changes(rope.slice(..), LineEnding::LF, &out_of_order).expect("convertible");

        assert_eq!(changes.len(), 2);
        assert!(changes[0].0 < changes[1].0, "sorted by position, not by arrival");
        assert_eq!(changes[0], (2, 4, Some(Tendril::from(" "))));
    }

    #[test]
    fn an_empty_replacement_is_a_deletion() {
        let rope = Rope::from_str("a  b\n");

        let changes =
            changes(rope.slice(..), LineEnding::LF, &[edit(0, 1, 3, "")]).expect("convertible");

        assert_eq!(changes[0], (1, 3, None));
    }

    /// Half an edit leaves the file worse than not making it.
    #[test]
    fn one_unusable_edit_refuses_the_whole_set() {
        let rope = Rope::from_str("one line\n");

        let mixed = vec![edit(0, 0, 3, "ONE"), edit(99, 0, 1, "?")];

        assert_eq!(changes(rope.slice(..), LineEnding::LF, &mixed), None);
    }

    #[test]
    fn overlapping_edits_are_refused() {
        let rope = Rope::from_str("abcdef\n");

        let overlapping = vec![edit(0, 0, 4, "x"), edit(0, 2, 6, "y")];

        assert_eq!(changes(rope.slice(..), LineEnding::LF, &overlapping), None);
    }

    /// The server has never been told what this document's lines end with, so what it sends
    /// has to be rewritten rather than spliced in as it arrived.
    #[test]
    fn replacement_text_takes_the_buffers_line_ending() {
        let rope = Rope::from_str("a\r\nb\r\n");

        let changes =
            changes(rope.slice(..), LineEnding::Crlf, &[edit(0, 0, 0, "use std::fmt;\n")])
                .expect("convertible");

        assert_eq!(changes[0], (0, 0, Some(Tendril::from("use std::fmt;\r\n"))));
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

    /// A file on disk keeps the line ending it already had, the same as a buffer does.
    #[test]
    fn a_file_of_crlf_lines_stays_crlf() {
        let text = "a\r\nb\r\n";

        let edited = edited_text(text, &[edit(0, 0, 0, "x\n")]).expect("fits");

        assert_eq!(edited, "x\r\na\r\nb\r\n");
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

    /// Renaming a Rust module is a move of its file.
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

    // ── Planning a buffer's edits ───────────────────────────────────────────

    const BUFFER: BufferId = 7;

    fn args(edits: &[TextEdit]) -> ApplyEditsArgs {
        ApplyEditsArgs {
            buffer_id: BUFFER,
            base_epoch: 3,
            edits: serde_json::to_string(edits).expect("serializable"),
        }
    }

    fn target<'a>(rope: &'a Rope, line_ending: LineEnding) -> Target<'a> {
        Target {
            id: BUFFER,
            path: Some(Path::new("/w/a.rs")),
            epoch: 3,
            rope,
            line_ending,
            cursor: 0,
        }
    }

    /// The text a plan produces, or a panic naming what it did instead.
    fn applied(rope: &Rope, planned: Planned) -> String {
        match planned {
            Planned::Apply(txn) => {
                let mut edited = rope.clone();
                assert!(txn.apply(&mut edited), "the transaction fits its own rope");
                edited.to_string()
            }
            Planned::Ignore => panic!("expected an edit, got nothing to do"),
            Planned::Refused(message) => panic!("expected an edit, got: {message}"),
        }
    }

    #[test]
    fn a_buffers_own_edits_are_applied() {
        let rope = Rope::from_str("let count = 1;\n");

        let planned = plan(target(&rope, LineEnding::LF), &args(&[edit(0, 4, 9, "total")]));

        assert_eq!(applied(&rope, planned), "let total = 1;\n");
    }

    /// The action reaches every window, so most editors it lands in are showing something
    /// else entirely.
    #[test]
    fn another_buffers_edits_are_left_alone() {
        let rope = Rope::from_str("let count = 1;\n");
        let mut elsewhere = target(&rope, LineEnding::LF);
        elsewhere.id = BUFFER + 1;

        let planned = plan(elsewhere, &args(&[edit(0, 4, 9, "total")]));

        assert!(matches!(planned, Planned::Ignore));
    }

    /// The user typing while the server worked leaves coordinates into text that is gone —
    /// and so does another window showing this same buffer having applied them already.
    #[test]
    fn edits_measured_against_an_older_version_are_dropped() {
        let rope = Rope::from_str("xlet count = 1;\n");
        let mut moved_on = target(&rope, LineEnding::LF);
        moved_on.epoch = 4;

        let planned = plan(moved_on, &args(&[edit(0, 4, 9, "total")]));

        assert!(matches!(planned, Planned::Ignore), "the buffer is not at the version named");
    }

    /// Silently dropping this is how a rename lands in three files out of five.
    #[test]
    fn edits_that_do_not_fit_are_reported_rather_than_dropped() {
        let rope = Rope::from_str("short\n");

        let planned = plan(target(&rope, LineEnding::LF), &args(&[edit(99, 0, 1, "?")]));

        let Planned::Refused(message) = planned else { panic!("expected a refusal") };
        assert!(message.contains("/w/a.rs"), "says which file: {message}");
    }

    #[test]
    fn overlapping_edits_are_reported_rather_than_dropped() {
        let rope = Rope::from_str("abcdef\n");

        let planned =
            plan(target(&rope, LineEnding::LF), &args(&[edit(0, 0, 4, "x"), edit(0, 2, 6, "y")]));

        assert!(matches!(planned, Planned::Refused(_)));
    }

    #[test]
    fn edits_that_cannot_be_read_are_reported_rather_than_dropped() {
        let rope = Rope::from_str("abcdef\n");
        let unreadable =
            ApplyEditsArgs { buffer_id: BUFFER, base_epoch: 3, edits: "not json".to_string() };

        let planned = plan(target(&rope, LineEnding::LF), &unreadable);

        assert!(matches!(planned, Planned::Refused(_)));
    }

    #[test]
    fn a_crlf_buffer_gets_crlf_back() {
        let rope = Rope::from_str("fn a() {}\r\n");

        let planned = plan(
            target(&rope, LineEnding::Crlf),
            &args(&[edit(0, 0, 0, "use std::collections::HashMap;\n")]),
        );

        assert_eq!(applied(&rope, planned), "use std::collections::HashMap;\r\nfn a() {}\r\n");
    }

    /// Several formatters answer with one edit covering the file. Mapping the cursor through
    /// that changeset lands it on the boundary of the replacement — the top or the bottom of
    /// the document — rather than where the user was.
    #[test]
    fn a_whole_document_rewrite_keeps_the_cursor_where_it_was() {
        let rope = Rope::from_str("fn a() {\nlet x = 1;\n}\n");
        let mut looking_at_x = target(&rope, LineEnding::LF);
        // The `x` on line 1.
        looking_at_x.cursor = 13;

        let planned = plan(
            looking_at_x,
            &args(&[TextEdit {
                range: Range {
                    start: Position { line: 0, character: 0 },
                    end: Position { line: 3, character: 0 },
                },
                new_text: "fn a() {\n    let x = 1;\n}\n".to_string(),
            }]),
        );

        let Planned::Apply(txn) = planned else { panic!("expected an edit") };
        let selection = txn.selection().expect("the cursor was put back").clone();
        let mut edited = rope.clone();
        assert!(txn.apply(&mut edited));
        let position = position::char_to_position(edited.slice(..), selection.primary().head);
        assert_eq!(position, Position { line: 1, character: 4 }, "the same line and column");
    }

    /// A document that came back shorter has nowhere to put the line the cursor was on.
    #[test]
    fn a_cursor_past_the_end_of_a_rewrite_clamps_into_it() {
        let rope = Rope::from_str("a\nb\nc\n");
        let mut on_the_last_line = target(&rope, LineEnding::LF);
        on_the_last_line.cursor = 4;

        let planned = plan(
            on_the_last_line,
            &args(&[TextEdit {
                range: Range {
                    start: Position { line: 0, character: 0 },
                    end: Position { line: 3, character: 0 },
                },
                new_text: "a\n".to_string(),
            }]),
        );

        let Planned::Apply(txn) = planned else { panic!("expected an edit") };
        let selection = txn.selection().expect("the cursor was put back").clone();
        assert!(selection.primary().head <= 2, "inside the document that came back");
    }

    /// Edits that leave most of the document alone carry the cursor correctly by themselves.
    #[test]
    fn an_ordinary_edit_leaves_the_cursor_to_the_changeset() {
        let rope = Rope::from_str("let count = 1;\n");

        let planned = plan(target(&rope, LineEnding::LF), &args(&[edit(0, 4, 9, "total")]));

        let Planned::Apply(txn) = planned else { panic!("expected an edit") };
        assert!(txn.selection().is_none());
    }

    // ── Gathering a file's edits ────────────────────────────────────────────

    fn edits_change(path: &str, edits: Vec<TextEdit>) -> Change {
        Change::Edits { path: PathBuf::from(path), version: None, edits }
    }

    /// Both sets are stated against the document as it was, so applying one and then the other
    /// measures the second against text the first has already moved.
    #[test]
    fn a_file_named_twice_has_its_edits_gathered_into_one_set() {
        let changes = vec![
            edits_change("/w/a.rs", vec![edit(0, 0, 3, "xxxxx")]),
            edits_change("/w/a.rs", vec![edit(0, 4, 7, "yyy")]),
        ];

        let merged = merged(&changes);

        assert_eq!(merged.len(), 1, "one set for one file");
        let Change::Edits { edits, .. } = &merged[0] else { panic!("expected edits") };
        assert_eq!(edited_text("abc def\n", edits).expect("fits"), "xxxxx yyy\n");
    }

    #[test]
    fn different_files_are_left_as_they_came() {
        let changes = vec![
            edits_change("/w/a.rs", vec![edit(0, 0, 1, "a")]),
            edits_change("/w/b.rs", vec![edit(0, 0, 1, "b")]),
        ];

        assert_eq!(merged(&changes), changes);
    }

    /// A file operation is where a path stops naming the same file, so the edits on either
    /// side of one are about different documents.
    #[test]
    fn edits_are_not_gathered_across_a_file_operation() {
        let changes = vec![
            edits_change("/w/a.rs", vec![edit(0, 0, 1, "a")]),
            Change::Delete {
                path: PathBuf::from("/w/b.rs"),
                recursive: false,
                ignore_if_not_exists: false,
            },
            edits_change("/w/a.rs", vec![edit(0, 0, 1, "b")]),
        ];

        assert_eq!(merged(&changes), changes, "kept apart, and in the order they arrived");
    }
}
