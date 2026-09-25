//! Putting a [`WorkspaceEdit`](crate::wire::workspace::WorkspaceEdit) into the files it names.

use std::collections::HashMap;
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
use keydo_core::dispatch::DispatchBus;
use keydo_core::event::KeydoEvent;
use keydo_core::line_ending::LineEnding;
use keydo_core::line_ending::NATIVE_LINE_ENDING;
use keydo_core::line_ending::auto_detect_line_ending;
use keydo_core::line_ending::normalize_line_endings;
use keydo_core::notification::Notification;
use keydo_core::notification::UserNotification;
use keydo_core::plugin::PluginResult;
use keydo_core::plugin::deps::anyhow;
// `clap::Parser` derives expand to `clap::` paths, so the crate has to be nameable here.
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
use crate::servers::EditReply;
use crate::servers::Notice;
use crate::wire::document_version;
use crate::wire::position;
use crate::wire::position::TextEdit;
use crate::wire::uri;
use crate::wire::workspace::Change;
use crate::wire::workspace::WorkspaceEdit;

/// Turns server edits into char-range changes against `text`, in ascending order.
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
    // The protocol forbids overlap but does not promise order.
    changes.sort_by_key(|(start, end, _)| (*start, *end));
    if changes.windows(2).any(|pair| pair[0].1 > pair[1].0) {
        tracing::warn!("refusing overlapping edits from the server");
        return None;
    }
    Some(changes)
}

/// The text `edits` produce.
fn edited_text(text: &str, edits: &[TextEdit]) -> Option<String> {
    let rope = Rope::from_str(text);
    let line_ending = auto_detect_line_ending(&rope).unwrap_or(NATIVE_LINE_ENDING);
    let changes = changes(rope.slice(..), line_ending, edits)?;
    let mut edited = rope;
    // Back to front: an edit applied at the end cannot move the offsets of one before it.
    for (start, end, replacement) in changes.into_iter().rev() {
        edited.remove(start..end);
        if let Some(replacement) = replacement {
            edited.insert(start, &replacement);
        }
    }
    Some(edited.to_string())
}

/// What a file nothing has open would become, without writing it. `None` when the edits leave it
/// as it is.
///
/// Reading and fitting every file first is what makes a rename all-or-nothing: one file that
/// cannot be read or edited stops the others being written, rather than leaving the project half
/// renamed with nothing to undo.
pub(crate) fn edited_file(path: &Path, edits: &[TextEdit]) -> anyhow::Result<Option<String>> {
    let text = std::fs::read_to_string(path)
        .map_err(|err| anyhow::anyhow!("could not read {}: {err}", path.display()))?;
    let edited = edited_text(&text, edits)
        .ok_or_else(|| anyhow::anyhow!("the server's edits do not fit {}", path.display()))?;
    Ok((edited != text).then_some(edited))
}

/// Writes what [`edited_file`] worked out.
pub(crate) fn write_edited(path: &Path, text: &str) -> anyhow::Result<()> {
    std::fs::write(path, text)
        .map_err(|err| anyhow::anyhow!("could not write {}: {err}", path.display()))
}

/// One change list with each file's edits gathered into a single set.
pub(crate) fn merged(changes: &[Change]) -> Vec<Change> {
    let flush = |gathered: &mut Vec<(PathBuf, Option<i64>, Vec<TextEdit>)>,
                 out: &mut Vec<Change>| {
        out.extend(gathered.drain(..).map(|(path, version, edits)| Change::Edits {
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
                match gathered.iter_mut().find(|(named, ..)| named == path) {
                    // The first version named wins.
                    Some((_, held, all)) => {
                        *held = held.or(*version);
                        all.extend_from_slice(edits);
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
    /// The buffer's mutation epoch now.
    pub(crate) epoch: u64,
}

/// Every open buffer holding `path`.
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

/// The buffer a request was sent from, and the mutation epoch it was at when it went out.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Origin {
    pub(crate) buffer_id: BufferId,
    pub(crate) epoch: u64,
}

/// An edit to make, with the buffer it was asked from; `None` for one a server sent unasked.
pub(crate) struct ResolvedEdit {
    pub(crate) edit: WorkspaceEdit,
    pub(crate) origin: Option<Origin>,
    /// Set when a server asked for the edit and waits to hear whether it was made.
    pub(crate) reply: Option<EditReply>,
}

/// A server asked the client to make an edit, which is what running one of its commands comes to.
pub(crate) struct EditRequested;

impl KeydoEvent for EditRequested {
    type Payload = ResolvedEdit;
}

/// Applies one file's edits to the editor showing it.
pub(crate) struct ApplyEdits;

#[derive(Debug, Clone, clap::Parser, Serialize, Deserialize)]
pub(crate) struct ApplyEditsArgs {
    /// The buffer these edits belong to.
    pub(crate) buffer_id: BufferId,
    /// The mutation epoch the edits describe.
    pub(crate) base_epoch: u64,
    /// The edits, as JSON: action params travel as a command line.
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
    path: Option<&'a Path>,
    epoch: u64,
    rope: &'a Rope,
    line_ending: LineEnding,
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
    /// Another buffer's edits.
    NotMine,
    /// This buffer's edits, and nothing in them changes it.
    Unchanged,
    /// This buffer's edits, measured against text it has moved past.
    Stale,
    /// This buffer's edits, and they cannot be used.
    Refused(String),
}

/// What became of the edits one `ApplyEdits` carried to their buffer.
pub(crate) struct EditsLanded;

impl KeydoEvent for EditsLanded {
    type Payload = Landing;
}

pub(crate) struct Landing {
    pub buffer_id: BufferId,
    pub base_epoch: u64,
    pub outcome: Landed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Landed {
    Applied,
    Unchanged,
    /// Stale or refused: the buffer does not have them.
    Dropped,
}

fn plan(target: Target<'_>, args: &ApplyEditsArgs) -> Planned {
    if target.id != args.buffer_id {
        return Planned::NotMine;
    }
    if target.epoch != args.base_epoch {
        tracing::debug!(
            buffer = %target.name(),
            "dropping edits: the buffer moved on since they were measured"
        );
        return Planned::Stale;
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
        return Planned::Unchanged;
    }
    let Some(changes) = changes(target.rope.slice(..), target.line_ending, &edits) else {
        return Planned::Refused(format!("the server's edits do not fit {}", target.name()));
    };
    if changes
        .iter()
        .all(|(from, to, text)| from == to && text.as_ref().is_none_or(|t| t.is_empty()))
    {
        return Planned::Unchanged;
    }
    let restored = whole_document_cursor(target.rope, &changes, target.cursor);
    let txn = Transaction::change(target.rope, changes.into_iter());
    Planned::Apply(match restored {
        Some(cursor) => txn.with_selection(Selection::point(cursor)),
        None => txn,
    })
}

/// Where to put the cursor when one edit replaces the whole document.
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
    let outcome = match planned {
        Planned::Apply(txn) => {
            if editor.apply_change(txn, ctx.runtime()) {
                Landed::Applied
            } else {
                Landed::Dropped
            }
        }
        Planned::NotMine => return Ok(WidgetActionOutcome::Done),
        Planned::Unchanged => Landed::Unchanged,
        Planned::Stale => Landed::Dropped,
        Planned::Refused(message) => {
            tracing::warn!("{message}");
            ctx.dispatch().dispatch_event::<UserNotification>(Notification::error(message));
            Landed::Dropped
        }
    };
    let landing = Landing {
        buffer_id: payload.params.buffer_id,
        base_epoch: payload.params.base_epoch,
        outcome,
    };
    ctx.dispatch().dispatch_event::<EditsLanded>(landing);
    Ok(WidgetActionOutcome::Done)
}

/// Creates a file the server asked for. An existing file is left alone unless `overwrite`.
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

/// Moves a file.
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
    /// Puts a `WorkspaceEdit` into every file it names.
    pub(crate) fn apply_workspace_edit(
        &mut self,
        resolved: &ResolvedEdit,
        ctx: &mut dyn ExecutionContext,
    ) -> PluginResult {
        let outcome = self.put_workspace_edit(resolved, ctx);
        if let Some(reply) = &resolved.reply {
            // Open buffers take their edits later: one edited first drops them after this said
            // applied.
            reply.answer(outcome.map(drop));
        }
        Ok(())
    }

    /// Puts a `WorkspaceEdit` into every file it names, and says which open buffers it is still
    /// on its way to, with the version each was measured at. An error, already reported to the
    /// user, says why any part of it could not be made.
    pub(crate) fn put_workspace_edit(
        &mut self,
        resolved: &ResolvedEdit,
        ctx: &mut dyn ExecutionContext,
    ) -> Result<HashMap<BufferId, u64>, String> {
        let dispatch = ctx.dispatch().clone();
        let mut queued = HashMap::new();
        let mut failed = Vec::new();
        let changes = merged(&resolved.edit.changes);

        // Work out every closed file's new text before writing any of it.
        let mut pending_writes: Vec<(PathBuf, String)> = Vec::new();
        let mut blocked = Vec::new();
        for change in &changes {
            let Change::Edits { path, edits, .. } = change else { continue };
            if !open_buffers(ctx.buffers(), path).is_empty() {
                continue;
            }
            match edited_file(path, edits) {
                Ok(Some(text)) => pending_writes.push((path.clone(), text)),
                Ok(None) => {}
                Err(err) => blocked.push(err.to_string()),
            }
        }
        if !blocked.is_empty() {
            for failure in &blocked {
                tracing::error!("workspace edit: {failure}");
            }
            let first = blocked.first().cloned().unwrap_or_default();
            let message = match blocked.len() {
                1 => format!("Nothing was changed: {first}"),
                n => format!("Nothing was changed: {first} (and {} more)", n - 1),
            };
            dispatch.dispatch_event::<UserNotification>(Notification::error(message.clone()));
            return Err(message);
        }
        let mut pending_writes: HashMap<PathBuf, String> = pending_writes.into_iter().collect();

        for change in &changes {
            match change {
                Change::Edits { path, version, edits } => {
                    let open = open_buffers(ctx.buffers(), path);
                    if open.is_empty() {
                        if let Some(text) = pending_writes.remove(path.as_path())
                            && let Err(err) = write_edited(path, &text)
                        {
                            failed.push(err.to_string());
                        }
                        continue;
                    }
                    let edits = match serde_json::to_string(edits) {
                        Ok(edits) => edits,
                        Err(err) => {
                            failed.push(format!("{}: {err}", path.display()));
                            continue;
                        }
                    };
                    for buffer in open {
                        // A named version wins.
                        let base_epoch = match version.and_then(|v| u64::try_from(v).ok()) {
                            Some(version) => version,
                            // No version given: the epoch the question was asked at, if this
                            // is the buffer it was asked from. An edit nobody asked for has
                            // no such epoch, and the buffer as it stands is the best there is.
                            None => resolved
                                .origin
                                .filter(|origin| origin.buffer_id == buffer.id)
                                .map_or(buffer.epoch, |origin| origin.epoch),
                        };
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
                            });
                        let resolved = request.and_then(|request| {
                            request.resolve(ctx.action_registry()).map_err(Into::into)
                        });
                        // One file that cannot be turned into an edit does not cancel the rest.
                        let invocation = match resolved {
                            Ok(invocation) => invocation,
                            Err(err) => {
                                failed.push(format!("{}: {err}", path.display()));
                                continue;
                            }
                        };
                        if let Some(invocation) = invocation {
                            // Only windows with an editor focused; anywhere else this fails
                            // as "wrong context".
                            let mut taken = false;
                            for window_id in self.windows().collect::<Vec<_>>() {
                                let takes_edits = ctx.window(window_id).is_some_and(|window| {
                                    window.focused_widget().typed::<Editor>().is_some()
                                        && window.active_buffer_id() == Some(buffer.id)
                                });
                                if takes_edits {
                                    dispatch.dispatch_action_to(window_id, invocation.clone());
                                    taken = true;
                                }
                            }
                            if taken {
                                queued.insert(buffer.id, base_epoch);
                            } else {
                                failed.push(format!(
                                    "{} is not in a focused editor, so its edits were dropped",
                                    path.display()
                                ));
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
                    // Resolved before the move: afterwards there is nothing at `from` to find.
                    let from = canonical(from);
                    match rename(&from, to, *overwrite, *ignore_if_exists) {
                        Ok(()) => self.reopen_renamed(&from, to, ctx.buffers(), ctx.dispatch()),
                        Err(err) => failed.push(err.to_string()),
                    }
                }
                Change::Delete { path, recursive, ignore_if_not_exists } => {
                    // Resolved before the delete: afterwards there is nothing there to find.
                    let path = canonical(path);
                    match delete(&path, *recursive, *ignore_if_not_exists) {
                        Ok(()) => self.close_deleted(&path),
                        Err(err) => failed.push(err.to_string()),
                    }
                }
            }
        }
        for failure in &failed {
            tracing::error!("workspace edit: {failure}");
        }
        if let Some(first) = failed.first() {
            let message = match failed.len() {
                1 => first.clone(),
                n => format!("{first} (and {} more)", n - 1),
            };
            dispatch.dispatch_event::<UserNotification>(Notification::error(message.clone()));
            return Err(message);
        }
        Ok(queued)
    }

    /// Tells the servers a file gone from disk is closed, and drops what was said about it.
    pub(crate) fn close_deleted(&mut self, path: &Path) {
        let path = canonical(path);
        for buffer_id in self.buffers_for_path(&path) {
            let Some(tracked) = self.tracked.remove(&buffer_id) else { continue };
            for attached in tracked.servers {
                self.servers.notify(&attached, Notice::DidClose { uri: tracked.uri.clone() });
            }
        }
        self.diagnostics.forget_file(&path);
    }

    /// Tells the servers a renamed file closed under its old name and opened under its new one.
    pub(crate) fn reopen_renamed(
        &mut self,
        from: &Path,
        to: &Path,
        buffers: &BufferStore,
        dispatch: &DispatchBus,
    ) {
        // Asked of this plugin's own tracking: `canonicalize` needs a file still on disk.
        let to = canonical(to);
        let holding = self.buffers_for_path(from);
        for (buffer_id, buffer) in buffers.retarget(&holding, &to) {
            let (version, text) = {
                let buffer = buffer.read();
                (document_version(buffer.history.mutation_epoch()), buffer.rope.clone())
            };
            let Some(tracked) = self.tracked.get_mut(&buffer_id) else { continue };
            let was = std::mem::replace(&mut tracked.path, to.clone());
            let old_uri = std::mem::replace(&mut tracked.uri, uri::from_path(&to));
            // The record of what the servers hold moves with the name. Left behind, the old
            // path's entry is unreachable and the new one has none, so the next edit finds
            // nothing to describe a change against and resends the whole document.
            if let Some(held) = self.sent.remove(&was) {
                self.sent.insert(to.clone(), held);
            }
            let new_uri = tracked.uri.clone();
            let language_id = tracked.language_id.clone();
            let servers = tracked.servers.clone();
            // Nothing holds the old name any more.
            if self.buffers_for_path(&was).is_empty() {
                self.diagnostics.forget_file(&was);
            }
            for attached in servers {
                self.servers.notify(&attached, Notice::DidClose { uri: old_uri.clone() });
                // To a server a document is its URI, so the new name is one it has not seen.
                self.servers.notify(
                    &attached,
                    Notice::DidOpen {
                        uri: new_uri.clone(),
                        language_id: language_id.clone(),
                        version,
                        text: text.clone(),
                    },
                );
            }
            self.mark_due([buffer_id]);
        }
        self.settling.arm(dispatch);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wire::position::Position;
    use crate::wire::position::Range;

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

    #[test]
    fn an_insertion_sorts_ahead_of_a_replacement_starting_where_it_does() {
        let rope = Rope::from_str("abcdef\n");
        let same_offset = vec![edit(0, 2, 5, "XYZ"), edit(0, 2, 2, "in")];

        let changes = changes(rope.slice(..), LineEnding::LF, &same_offset)
            .expect("an insertion at the edge of a replacement is not an overlap");

        assert_eq!(
            changes,
            [(2, 2, Some(Tendril::from("in"))), (2, 5, Some(Tendril::from("XYZ")))],
            "the shorter range first, or the pair reads as overlapping"
        );
    }

    #[test]
    fn overlapping_edits_are_refused() {
        let rope = Rope::from_str("abcdef\n");

        let overlapping = vec![edit(0, 0, 4, "x"), edit(0, 2, 6, "y")];

        assert_eq!(changes(rope.slice(..), LineEnding::LF, &overlapping), None);
    }

    #[test]
    fn several_edits_all_land_where_they_were_measured() {
        let text = "a a a\n";
        let edits = vec![edit(0, 0, 1, "one"), edit(0, 2, 3, "two"), edit(0, 4, 5, "three")];

        assert_eq!(edited_text(text, &edits).expect("fits"), "one two three\n");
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

        let edited = edited_file(&path, &[edit(0, 4, 9, "total")]).expect("fits").expect("changed");
        write_edited(&path, &edited).expect("written");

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
    fn a_rename_onto_an_existing_file_can_be_asked_to_do_nothing() {
        let dir = scratch("forgiven");
        let from = dir.join("a.rs");
        let to = dir.join("b.rs");
        std::fs::write(&from, "from\n").expect("write");
        std::fs::write(&to, "keep me\n").expect("write");

        rename(&from, &to, false, true).expect("forgiven");

        assert_eq!(std::fs::read_to_string(&to).expect("read"), "keep me\n");
        assert!(from.exists(), "and the file stayed where it was");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_create_told_to_overwrite_empties_what_is_there() {
        let dir = scratch("overwrite");
        let path = dir.join("there.rs");
        std::fs::write(&path, "mine\n").expect("write");

        create(&path, true, false).expect("overwrite was asked for");

        assert_eq!(std::fs::read_to_string(&path).expect("read"), "");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_create_in_a_directory_that_does_not_exist_makes_it() {
        let dir = scratch("create-nested");
        let path = dir.join("deep/inside/new.rs");

        create(&path, false, false).expect("created");

        assert_eq!(std::fs::read_to_string(&path).expect("read"), "");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_delete_takes_the_file_off_disk() {
        let dir = scratch("delete-file");
        let path = dir.join("gone.rs");
        std::fs::write(&path, "bye\n").expect("write");

        delete(&path, false, false).expect("deleted");

        assert!(!path.exists());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_delete_of_a_directory_needs_to_be_told_it_is_recursive() {
        let dir = scratch("delete-dir");
        let tree = dir.join("module");
        std::fs::create_dir_all(&tree).expect("temp dir");
        std::fs::write(tree.join("mod.rs"), "pub mod a;\n").expect("write");

        assert!(delete(&tree, false, false).is_err(), "a directory is not a file");
        assert!(tree.exists());

        delete(&tree, true, false).expect("recursive was asked for");
        assert!(!tree.exists());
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

    #[test]
    fn one_edit_that_does_not_fit_refuses_a_whole_file() {
        let dir = scratch("unfit");
        let path = dir.join("closed.rs");
        std::fs::write(&path, "short\n").expect("write");

        let refused = edited_file(&path, &[edit(0, 0, 1, "x"), edit(99, 0, 1, "?")])
            .expect_err("one edit off the end refuses the usable one alongside it");

        assert!(refused.to_string().contains("closed.rs"), "says which file: {refused}");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_file_the_edits_leave_alone_is_not_rewritten() {
        let dir = scratch("no-op");
        let path = dir.join("same.rs");
        std::fs::write(&path, "let count = 1;\n").expect("write");

        let edited = edited_file(&path, &[edit(0, 4, 9, "count")]).expect("fits");

        assert!(edited.is_none(), "nothing to write is what stops a rename touching every file");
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

    fn target(rope: &Rope, line_ending: LineEnding) -> Target<'_> {
        Target {
            id: BUFFER,
            path: Some(Path::new("/w/a.rs")),
            epoch: 3,
            rope,
            line_ending,
            cursor: 0,
        }
    }

    fn applied(rope: &Rope, planned: Planned) -> String {
        match planned {
            Planned::Apply(txn) => {
                let mut edited = rope.clone();
                assert!(txn.apply(&mut edited), "the transaction fits its own rope");
                edited.to_string()
            }
            Planned::NotMine | Planned::Unchanged | Planned::Stale => {
                panic!("expected an edit, got nothing to do")
            }
            Planned::Refused(message) => panic!("expected an edit, got: {message}"),
        }
    }

    #[test]
    fn a_buffers_own_edits_are_applied() {
        let rope = Rope::from_str("let count = 1;\n");

        let planned = plan(target(&rope, LineEnding::LF), &args(&[edit(0, 4, 9, "total")]));

        assert_eq!(applied(&rope, planned), "let total = 1;\n");
    }

    #[test]
    fn another_buffers_edits_are_left_alone() {
        let rope = Rope::from_str("let count = 1;\n");
        let mut elsewhere = target(&rope, LineEnding::LF);
        elsewhere.id = BUFFER + 1;

        let planned = plan(elsewhere, &args(&[edit(0, 4, 9, "total")]));

        assert!(matches!(planned, Planned::NotMine));
    }

    #[test]
    fn edits_measured_against_an_older_version_are_dropped() {
        let rope = Rope::from_str("xlet count = 1;\n");
        let mut moved_on = target(&rope, LineEnding::LF);
        moved_on.epoch = 4;

        let planned = plan(moved_on, &args(&[edit(0, 4, 9, "total")]));

        assert!(matches!(planned, Planned::Stale), "the buffer is not at the version named");
    }

    #[test]
    fn edits_that_do_not_fit_are_reported_rather_than_dropped() {
        let rope = Rope::from_str("short\n");

        let planned = plan(target(&rope, LineEnding::LF), &args(&[edit(99, 0, 1, "?")]));

        let Planned::Refused(message) = planned else { panic!("expected a refusal") };
        assert!(message.contains("/w/a.rs"), "says which file: {message}");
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

    #[test]
    fn an_ordinary_edit_leaves_the_cursor_to_the_changeset() {
        let rope = Rope::from_str("let count = 1;\n");

        let inside = plan(target(&rope, LineEnding::LF), &args(&[edit(0, 4, 9, "total")]));
        let Planned::Apply(txn) = inside else { panic!("expected an edit") };
        assert!(txn.selection().is_none());

        // Anchored at the start but stopping short of the end, so not a whole-document rewrite.
        let from_the_start = plan(target(&rope, LineEnding::LF), &args(&[edit(0, 0, 3, "const")]));
        let Planned::Apply(txn) = from_the_start else { panic!("expected an edit") };
        assert!(txn.selection().is_none(), "the cursor is not dragged to the front");
    }

    // ── Gathering a file's edits ────────────────────────────────────────────

    fn edits_change(path: &str, edits: Vec<TextEdit>) -> Change {
        Change::Edits { path: PathBuf::from(path), version: None, edits }
    }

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
    fn the_first_version_a_file_is_named_under_is_the_one_kept() {
        let changes = vec![
            Change::Edits {
                path: PathBuf::from("/w/a.rs"),
                version: Some(1),
                edits: vec![edit(0, 0, 1, "a")],
            },
            Change::Edits {
                path: PathBuf::from("/w/a.rs"),
                version: Some(2),
                edits: vec![edit(0, 2, 3, "b")],
            },
        ];

        let merged = merged(&changes);

        let Change::Edits { version, .. } = &merged[0] else { panic!("expected edits") };
        assert_eq!(*version, Some(1), "the set is measured against the version it started from");
    }

    #[test]
    fn different_files_are_left_as_they_came() {
        let changes = vec![
            edits_change("/w/a.rs", vec![edit(0, 0, 1, "a")]),
            edits_change("/w/b.rs", vec![edit(0, 0, 1, "b")]),
        ];

        assert_eq!(merged(&changes), changes);
    }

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

    // ── Putting a whole workspace edit into place ───────────────────────────

    use std::sync::Arc;
    use std::sync::Mutex;

    use keydo_core::action::ActionRegistry;
    use keydo_core::action::ActionRegistryBuilder;
    use keydo_core::buffer::core::Buffer;
    use keydo_core::buffer::core::FileLoad;
    use keydo_core::buffer::store::BufferHandle;
    use keydo_core::config::GlobalConfig;
    use keydo_core::dispatch::DispatchMessage;
    use keydo_core::dispatch::DispatchSink;
    use keydo_core::extensions::GlobalExtensions;
    use keydo_core::keymap::KeymapRegistry;
    use keydo_core::runtime::GlobalRuntime;
    use keydo_core::server::ServerSnapshot;
    use keydo_core::tui::widget::document::layout::GlobalLayoutRegistry;
    use keydo_core::window::WindowContext;
    use keydo_core::window::WindowId;
    use keydo_core::workspace::WorkspaceSnapshot;
    use serde_json::json;

    use crate::wire::jsonrpc::Message;
    use crate::wire::jsonrpc::RequestId;

    /// Every notification the editor was asked to show the user.
    #[derive(Default)]
    struct Reported(Mutex<Vec<Notification>>);

    impl DispatchSink for Reported {
        fn dispatch(&self, message: DispatchMessage) {
            let DispatchMessage::Event(event) = message else { return };
            if let Ok(notification) = event.payload.downcast::<Notification>() {
                self.0.lock().expect("not poisoned").push(*notification);
            }
        }
    }

    /// Only the handles `apply_workspace_edit` reads; the rest of the trait panics if touched.
    struct Ctx {
        buffers: Arc<BufferStore>,
        dispatch: DispatchBus,
        actions: ActionRegistry,
        reported: Arc<Reported>,
        // Dropping a handle releases the buffer, so the store's contents live as long as this.
        open: Vec<BufferHandle>,
    }

    impl Ctx {
        fn new() -> Self {
            let reported = Arc::new(Reported::default());
            let mut builder = ActionRegistryBuilder::new();
            builder.register_inventory_widget_actions().expect("the widget actions register");
            Self {
                buffers: Arc::new(BufferStore::new()),
                dispatch: DispatchBus::new(reported.clone()),
                actions: builder.finish().expect("a registry"),
                reported,
                open: Vec::new(),
            }
        }

        /// Opens `path` in a buffer at mutation epoch 0, the way a `didOpen` would have.
        fn open(&mut self, path: &Path) -> BufferId {
            let buffer = Buffer::from_rope_with_source(
                BufferSource::File { path: path.to_path_buf(), load: FileLoad::Complete },
                Rope::from_str("let count = 1;\n"),
                None,
            );
            let id = buffer.id;
            self.open.push(self.buffers.insert(buffer));
            id
        }

        fn reported(&self) -> Vec<String> {
            self.reported
                .0
                .lock()
                .expect("not poisoned")
                .iter()
                .map(|notification| notification.message.clone())
                .collect()
        }
    }

    impl ExecutionContext for Ctx {
        fn buffers(&self) -> &Arc<BufferStore> {
            &self.buffers
        }
        fn config(&self) -> &Arc<GlobalConfig> {
            unimplemented!("a workspace edit does not read the config")
        }
        fn runtime(&self) -> &Arc<GlobalRuntime> {
            unimplemented!("a workspace edit does not read the runtime")
        }
        fn keymaps(&self) -> &Arc<KeymapRegistry> {
            unimplemented!("a workspace edit does not read the keymaps")
        }
        fn server(&self) -> &ServerSnapshot {
            unimplemented!("a workspace edit does not read the server")
        }
        fn workspace(&self) -> &WorkspaceSnapshot<'_> {
            unimplemented!("a workspace edit does not read the workspace")
        }
        fn globals(&self) -> &GlobalExtensions {
            unimplemented!("a workspace edit does not read the globals")
        }
        fn layouts(&self) -> &Arc<GlobalLayoutRegistry> {
            unimplemented!("a workspace edit does not read the layouts")
        }
        fn current_window_id(&self) -> Option<WindowId> {
            None
        }
        fn window(&mut self, _window_id: WindowId) -> Option<WindowContext<'_>> {
            None
        }
        fn dispatch(&self) -> &DispatchBus {
            &self.dispatch
        }
        fn action_registry(&self) -> &ActionRegistry {
            &self.actions
        }
    }

    fn apply(ctx: &mut Ctx, origin: Origin, changes: Vec<Change>) {
        LspPlugin::default()
            .apply_workspace_edit(
                &ResolvedEdit {
                    edit: WorkspaceEdit { changes },
                    origin: Some(origin),
                    reply: None,
                },
                ctx as &mut dyn ExecutionContext,
            )
            .expect("a refused edit is reported, not returned as a failure");
    }

    #[test]
    fn one_file_that_cannot_be_edited_stops_the_others_being_written() {
        let dir = scratch("all-or-nothing");
        let good = dir.join("good.rs");
        let bad = dir.join("bad.rs");
        std::fs::write(&good, "let count = 1;\n").expect("write");
        std::fs::write(&bad, "short\n").expect("write");
        let mut ctx = Ctx::new();

        apply(
            &mut ctx,
            Origin { buffer_id: 1, epoch: 0 },
            vec![
                Change::Edits {
                    path: good.clone(),
                    version: None,
                    edits: vec![edit(0, 4, 9, "total")],
                },
                Change::Edits { path: bad, version: None, edits: vec![edit(99, 0, 1, "?")] },
            ],
        );

        assert_eq!(
            std::fs::read_to_string(&good).expect("read"),
            "let count = 1;\n",
            "the file that did fit was not written either"
        );
        let reported = ctx.reported();
        assert_eq!(reported.len(), 1, "one refusal for the whole edit: {reported:?}");
        assert!(
            reported[0].starts_with("Nothing was changed:"),
            "says nothing happened: {}",
            reported[0]
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_version_the_server_named_is_what_the_buffer_is_held_to() {
        let path = PathBuf::from("/w/named.rs");
        let mut ctx = Ctx::new();
        let buffer_id = ctx.open(&path);

        // The buffer and the request it answers are both at epoch 0; the server named 9.
        apply(
            &mut ctx,
            Origin { buffer_id, epoch: 0 },
            vec![Change::Edits { path, version: Some(9), edits: vec![edit(0, 4, 9, "total")] }],
        );

        let reported = ctx.reported();
        assert_eq!(reported.len(), 1, "expected a refusal: {reported:?}");
        assert!(
            reported[0].contains("changed while the server worked"),
            "the named version is not the buffer's: {}",
            reported[0]
        );
    }

    #[test]
    fn without_a_version_the_asking_buffer_is_held_to_the_epoch_it_asked_at() {
        let path = PathBuf::from("/w/asking.rs");
        let mut ctx = Ctx::new();
        let buffer_id = ctx.open(&path);

        // The buffer is at epoch 0, so it has moved on since the question went out at 9.
        apply(
            &mut ctx,
            Origin { buffer_id, epoch: 9 },
            vec![Change::Edits { path, version: None, edits: vec![edit(0, 4, 9, "total")] }],
        );

        let reported = ctx.reported();
        assert_eq!(reported.len(), 1, "expected a refusal: {reported:?}");
        assert!(
            reported[0].contains("changed while the server worked"),
            "the asking buffer is not where it was: {}",
            reported[0]
        );
    }

    #[test]
    fn without_a_version_a_buffer_that_did_not_ask_is_held_to_its_own_epoch() {
        let path = PathBuf::from("/w/bystander.rs");
        let mut ctx = Ctx::new();
        let buffer_id = ctx.open(&path);

        // Another buffer asked, and it was at epoch 9; this one is where it has always been.
        apply(
            &mut ctx,
            Origin { buffer_id: buffer_id + 1, epoch: 9 },
            vec![Change::Edits { path, version: None, edits: vec![edit(0, 4, 9, "total")] }],
        );

        let reported = ctx.reported();
        assert_eq!(reported.len(), 1, "expected the edits to reach dispatch: {reported:?}");
        assert!(
            reported[0].contains("not in a focused editor"),
            "the edits got as far as looking for a window: {}",
            reported[0]
        );
    }

    /// Applies an edit a server asked for, and hands back every answer it was sent.
    fn answers(ctx: &mut Ctx, changes: Vec<Change>) -> Vec<Message> {
        let (outgoing, mut wire) = tokio::sync::mpsc::unbounded_channel();
        let resolved = ResolvedEdit {
            edit: WorkspaceEdit { changes },
            origin: None,
            reply: Some(EditReply::new(RequestId::Number(7), outgoing)),
        };
        LspPlugin::default()
            .apply_workspace_edit(&resolved, ctx as &mut dyn ExecutionContext)
            .expect("a refused edit is reported, not returned as a failure");
        drop(resolved);
        std::iter::from_fn(|| wire.try_recv().ok()).collect()
    }

    #[test]
    fn a_server_is_told_the_edit_it_asked_for_was_made() {
        let dir = scratch("told-made");
        let path = dir.join("closed.rs");
        std::fs::write(&path, "let count = 1;\n").expect("write");
        let mut ctx = Ctx::new();

        let answers = answers(
            &mut ctx,
            vec![Change::Edits {
                path: path.clone(),
                version: None,
                edits: vec![edit(0, 4, 9, "total")],
            }],
        );

        assert_eq!(std::fs::read_to_string(&path).expect("read"), "let total = 1;\n");
        assert_eq!(answers, [Message::ok(RequestId::Number(7), json!({ "applied": true }))]);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_server_is_told_why_the_edit_it_asked_for_was_not_made() {
        let dir = scratch("told-refused");
        let path = dir.join("short.rs");
        std::fs::write(&path, "short\n").expect("write");
        let mut ctx = Ctx::new();

        let answers = answers(
            &mut ctx,
            vec![Change::Edits { path, version: None, edits: vec![edit(99, 0, 1, "?")] }],
        );

        let reported = ctx.reported();
        assert_eq!(reported.len(), 1, "the user is told as before: {reported:?}");
        let expected = json!({ "applied": false, "failureReason": reported[0] });
        assert_eq!(answers, [Message::ok(RequestId::Number(7), expected)]);
        std::fs::remove_dir_all(&dir).ok();
    }
}
