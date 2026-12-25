//! Putting a [`WorkspaceEdit`](crate::wire::workspace::WorkspaceEdit) into the files it names.

use std::collections::HashMap;
use std::path::Path;
use std::path::PathBuf;

use anyhow::Context;
use gen_lsp_types::Position;
use gen_lsp_types::TextEdit;
use keydo_core::Tendril;
use keydo_core::action::Action;
use keydo_core::action::ClapParams;
use keydo_core::action::WidgetActionOutcome;
use keydo_core::action::WidgetTarget;
use keydo_core::buffer::core::Buffer;
use keydo_core::buffer::core::EditRejected;
use keydo_core::buffer::store::BufferReads;
use keydo_core::buffer::store::canonical;
use keydo_core::context::Ctx;
use keydo_core::context::CtxMut;
use keydo_core::context::Global;
use keydo_core::context::InWindow;
use keydo_core::context::Of;
use keydo_core::event::Event;
use keydo_core::line_ending::LineEnding;
use keydo_core::line_ending::NATIVE_LINE_ENDING;
use keydo_core::line_ending::auto_detect_line_ending;
use keydo_core::line_ending::normalize_line_endings;
use keydo_core::notification::Notification;
use keydo_core::notification::UserNotification;
// `clap::Parser` derives expand to `clap::` paths, so the crate has to be nameable here.
use keydo_core::selection::Selection;
use keydo_core::transaction::Transaction;
use keydo_core::tui::widget::editor::Editor;
use keydo_snippet::Snippet;
use keydo_snippet::session;
use keydo_snippet::session::Indenting;
use keydo_stdx::error::with_causes;
use keydo_types::BufferId;
use ropey::Rope;
use ropey::RopeSlice;
use serde::Deserialize;
use serde::Serialize;

use crate::LspPlugin;
use crate::servers::EditReply;
use crate::servers::Notice;
use crate::wire::document_version;
use crate::wire::position;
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
    edited(rope, line_ending, edits).map(String::from)
}

/// `rope` with `edits` applied, their new line breaks in `line_ending`.
pub(crate) fn edited(rope: Rope, line_ending: LineEnding, edits: &[TextEdit]) -> Option<Rope> {
    let changes = changes(rope.slice(..), line_ending, edits)?;
    let mut edited = rope;
    // Back to front: an edit applied at the end cannot move the offsets of one before it.
    for (start, end, replacement) in changes.into_iter().rev() {
        edited.remove(start..end);
        if let Some(replacement) = replacement {
            edited.insert(start, &replacement);
        }
    }
    Some(edited)
}

/// What a file nothing has open would become, without writing it. `None` when the edits leave it
/// as it is.
///
/// Reading and fitting every file first is what makes a rename all-or-nothing: one file that
/// cannot be read or edited stops the others being written, rather than leaving the project half
/// renamed with nothing to undo.
pub(crate) fn edited_file(path: &Path, edits: &[TextEdit]) -> anyhow::Result<Option<String>> {
    let text = std::fs::read_to_string(path)
        .with_context(|| format!("Could not read {}", path.display()))?;
    let edited = edited_text(&text, edits)
        .ok_or_else(|| anyhow::anyhow!("The server's edits do not fit {}", path.display()))?;
    Ok((edited != text).then_some(edited))
}

/// Writes what [`edited_file`] worked out.
pub(crate) fn write_edited(path: &Path, text: &str) -> anyhow::Result<()> {
    std::fs::write(path, text).with_context(|| format!("Could not write {}", path.display()))
}

/// One change list with each file's edits gathered into a single set.
pub(crate) fn merged(changes: &[Change]) -> Vec<Change> {
    let flush = |gathered: &mut Vec<(PathBuf, Option<i32>, Vec<TextEdit>)>,
                 out: &mut Vec<Change>| {
        out.extend(gathered.drain(..).map(|(path, version, edits)| Change::Edits {
            path,
            version,
            edits,
        }));
    };

    let mut out: Vec<Change> = Vec::with_capacity(changes.len());
    // Each file's edits so far, in the order the files were first named.
    let mut gathered: Vec<(PathBuf, Option<i32>, Vec<TextEdit>)> = Vec::new();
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

/// Every open buffer holding all of `path`. A picker's preview holds a slice of the file, so
/// the file counts as closed and is written on disk.
pub(crate) fn open_buffers(buffers: &BufferReads, path: &Path) -> Vec<BufferId> {
    buffers.holding_file(path)
}

/// The document and text a request was measured against. Save As preserves the text epoch.
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::Args, Serialize, Deserialize)]
pub(crate) struct Origin {
    pub(crate) buffer_id: BufferId,
    pub(crate) source_generation: u64,
    pub(crate) epoch: u64,
}

impl Origin {
    pub(crate) fn of(buffer: &Buffer) -> Self {
        Self {
            buffer_id: buffer.id(),
            source_generation: buffer.source_generation(),
            epoch: buffer.history().mutation_epoch(),
        }
    }

    pub(crate) fn active(ctx: Ctx<'_, InWindow>) -> Option<Self> {
        let buffer = ctx.buffers().get(ctx.active_buffer_id()?)?;
        Some(Self::of(&buffer.read()))
    }

    pub(crate) fn same_document(self, other: Self) -> bool {
        self.buffer_id == other.buffer_id && self.source_generation == other.source_generation
    }

    pub(crate) fn still_open(self, buffers: &BufferReads) -> bool {
        buffers
            .get(self.buffer_id)
            .is_some_and(|buffer| self.same_document(Self::of(&buffer.read())))
    }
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

impl Event for EditRequested {
    type Payload = ResolvedEdit;
    type Scope = Global;
}

/// Applies one file's edits to the editor showing it.
pub(crate) struct ApplyEdits;

#[derive(Debug, Clone, clap::Parser, Serialize, Deserialize)]
pub(crate) struct ApplyEditsArgs {
    #[command(flatten)]
    pub(crate) origin: Origin,
    /// The edits, as JSON: action params travel as a command line.
    pub(crate) edits: String,
    /// The last edit's text is a snippet, whose tabstops are filled in once it is in.
    #[arg(long)]
    pub(crate) snippet: bool,
    /// The snippet's lines go in as written, not indented like the line it goes in on.
    #[arg(long)]
    pub(crate) as_is: bool,
}

impl Action for ApplyEdits {
    const ID: &'static str = "keydo_lsp.apply_edits";
    const TITLE: &'static str = "Apply Edits";
    const DESCRIPTION: &'static str =
        "Apply a language server's edits to the editor showing a file.";
    const CATEGORY: &'static str = "LSP";
    const SEARCHABLE: bool = false;
    type Params = ClapParams<ApplyEditsArgs>;
    type Target = WidgetTarget<Editor>;
}

keydo_core::register_action!(ApplyEdits, in *, apply_edits);

/// The buffer a set of edits is being offered to.
struct Target<'a> {
    origin: Origin,
    path: Option<&'a Path>,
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

/// Why an open buffer's edits were dropped when it moved on before they arrived.
fn stale(path: &Path) -> String {
    format!("{} changed while the server worked, so its edits were dropped", path.display())
}

/// What a buffer should do with a set of edits.
enum Planned {
    Apply(Transaction),
    /// Applied through a snippet session, the change at `at` inserting `snippet`, its lines
    /// indented as `indenting` says.
    Snippet {
        changes: Vec<keydo_core::transaction::Change>,
        at: usize,
        snippet: Snippet,
        indenting: Indenting,
    },
    /// Another buffer's edits.
    NotMine,
    /// This buffer's edits, and nothing in them changes it.
    Unchanged,
    /// This buffer's edits, measured against text it has moved past.
    Stale,
    /// This buffer's edits, and they cannot be used.
    Refused(String),
}

fn plan(target: Target<'_>, args: &ApplyEditsArgs) -> Planned {
    if target.origin.buffer_id != args.origin.buffer_id {
        return Planned::NotMine;
    }
    if target.origin != args.origin {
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
                "Could not read the edits for {}: {err}",
                target.name()
            ));
        }
    };
    if edits.is_empty() {
        return Planned::Unchanged;
    }
    // Read before the edits are sorted, which loses which one it was.
    let snippet = edits.last().filter(|_| args.snippet).and_then(|last| {
        let range = position::range_to_chars(target.rope.slice(..), last.range)?;
        Some((range, Snippet::parse(&last.new_text)))
    });
    let Some(changes) = changes(target.rope.slice(..), target.line_ending, &edits) else {
        return Planned::Refused(format!("The server's edits do not fit {}", target.name()));
    };
    // Sorting keeps edits over one range in order, so the snippet is the last over its own.
    if let Some((range, snippet)) = snippet
        && let Some(at) =
            changes.iter().rposition(|(from, to, _)| (*from, *to) == (range.start, range.end))
    {
        let indenting = if args.as_is { Indenting::AsIs } else { Indenting::Adjusted };
        return Planned::Snippet { changes, at, snippet, indenting };
    }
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
    let last = u32::try_from(replaced.len_lines().saturating_sub(1)).unwrap_or(u32::MAX);
    let line = was.line.min(last);
    position::position_to_char(replaced.slice(..), Position { line, ..was })
}

fn apply_edits(
    editor: &mut Editor,
    payload: &ClapParams<ApplyEditsArgs>,
    ctx: &mut CtxMut<'_, Of<Editor>>,
) -> anyhow::Result<WidgetActionOutcome<Editor>> {
    // Planned under a read lock and applied after it drops: `apply_change` takes a write lock.
    let planned = {
        let guard = editor.document().buffer().read();
        let path = guard.source().path();
        let target = Target {
            origin: Origin::of(&guard),
            path,
            rope: guard.rope(),
            line_ending: guard.line_ending(),
            cursor: editor.document().selection().primary().cursor(guard.rope().slice(..)),
        };
        plan(target, payload)
    };
    match planned {
        Planned::Apply(txn) => {
            if !editor.apply_change(txn, ctx.runtime()) {
                tracing::debug!("the editor did not take the server's edits");
            }
        }
        Planned::Snippet { changes, at, snippet, indenting } => {
            if !session::insert(editor, changes, at, &snippet, indenting, ctx) {
                tracing::debug!("the editor did not take the server's snippet");
            }
        }
        Planned::NotMine | Planned::Unchanged | Planned::Stale => {}
        Planned::Refused(message) => {
            tracing::warn!("{message}");
            ctx.dispatch().dispatch_event::<UserNotification>(Notification::error(message));
        }
    }
    Ok(WidgetActionOutcome::done())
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
            .with_context(|| format!("Could not make {}", parent.display()))?;
    }
    std::fs::write(path, "").with_context(|| format!("Could not create {}", path.display()))
}

/// Moves a file, returning whether it moved.
pub(crate) fn rename(
    from: &Path,
    to: &Path,
    overwrite: bool,
    ignore_if_exists: bool,
) -> anyhow::Result<bool> {
    if to.exists() && !overwrite {
        if ignore_if_exists {
            return Ok(false);
        }
        anyhow::bail!("{} is already there", to.display());
    }
    if let Some(parent) = to.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("Could not make {}", parent.display()))?;
    }
    std::fs::rename(from, to)
        .map(|()| true)
        .with_context(|| format!("Could not move {} to {}", from.display(), to.display()))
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
    result.with_context(|| format!("Could not delete {}", path.display()))
}

impl LspPlugin {
    /// Puts a `WorkspaceEdit` into every file it names.
    pub(crate) fn apply_workspace_edit(
        &mut self,
        resolved: &ResolvedEdit,
        ctx: &mut CtxMut<'_, Global>,
    ) -> anyhow::Result<()> {
        self.answer_edit(resolved, ctx);
        Ok(())
    }

    /// [`Self::put_edit`], then tells the server whether it was made if the server is waiting.
    pub(crate) fn answer_edit(&mut self, resolved: &ResolvedEdit, ctx: &mut CtxMut<'_, Global>) {
        let outcome = self.put_edit(resolved, ctx);
        if let Some(reply) = &resolved.reply {
            reply.answer(outcome.map(drop));
        }
    }

    /// Puts a `WorkspaceEdit` into every file it names, and returns the epoch each open buffer it
    /// edited is now at. An error, already reported to the user, says why any part of it could
    /// not be made.
    pub(crate) fn put_edit(
        &mut self,
        resolved: &ResolvedEdit,
        ctx: &mut CtxMut<'_, Global>,
    ) -> Result<HashMap<BufferId, u64>, String> {
        let (buffers, dispatch) = (ctx.buffers(), ctx.dispatch());
        if resolved.origin.is_some_and(|origin| !origin.still_open(buffers)) {
            let message = "The original document changed paths or closed. No edits were made.";
            dispatch.dispatch_event::<UserNotification>(Notification::error(message));
            return Err(message.into());
        }
        let loader = ctx.runtime().languages();
        let mut produced = HashMap::new();
        let mut failed = Vec::new();
        let changes = merged(&resolved.edit.changes);

        // Work out every closed file's new text before writing any of it.
        let mut pending_writes: Vec<(PathBuf, String)> = Vec::new();
        let mut blocked = Vec::new();
        for change in &changes {
            let Change::Edits { path, version, edits } = change else { continue };
            if !open_buffers(buffers, path).is_empty() {
                continue;
            }
            // A document version describes the editor's text, which may never have been on disk.
            if version.is_some() {
                blocked.push(stale(path));
                continue;
            }
            match edited_file(path, edits) {
                Ok(Some(text)) => pending_writes.push((path.clone(), text)),
                Ok(None) => {}
                Err(err) => blocked.push(with_causes(&*err)),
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
                    let open = open_buffers(buffers, path);
                    if open.is_empty() {
                        if let Some(text) = pending_writes.remove(path.as_path())
                            && let Err(err) = write_edited(path, &text)
                        {
                            failed.push(with_causes(&*err));
                        }
                        continue;
                    }
                    for buffer_id in open {
                        let Some(buffer) = buffers.get(buffer_id) else { continue };
                        let mut buffer = buffer.write();
                        // A named version wins.
                        let base_epoch = match version.and_then(|v| u64::try_from(v).ok()) {
                            Some(version) => version,
                            // No version given: the epoch the question was asked at, if this
                            // is the buffer it was asked from. An edit nobody asked for has
                            // no such epoch, and the buffer as it stands is the best there is.
                            None => resolved
                                .origin
                                .filter(|origin| origin.buffer_id == buffer_id)
                                .map_or(buffer.history().mutation_epoch(), |origin| origin.epoch),
                        };
                        // Before the ranges are read: against moved text they may not fit, and
                        // "changed" is the truer thing to say. `apply` refuses it either way.
                        if buffer.history().mutation_epoch() != base_epoch {
                            failed.push(stale(path));
                            continue;
                        }
                        let Some(ranges) =
                            self::changes(buffer.rope().slice(..), buffer.line_ending(), edits)
                        else {
                            failed
                                .push(format!("The server's edits do not fit {}", path.display()));
                            continue;
                        };
                        let changeset = Transaction::change(buffer.rope(), ranges.into_iter())
                            .changes()
                            .clone();
                        match buffer.apply(&changeset, base_epoch, loader) {
                            Ok(epoch) => {
                                produced.insert(buffer_id, epoch);
                            }
                            Err(EditRejected::Empty) => {}
                            Err(EditRejected::Stale { .. }) => failed.push(stale(path)),
                            Err(err) => {
                                failed.push(format!("{}: {}", path.display(), with_causes(&err)))
                            }
                        }
                    }
                }
                Change::Create { path, overwrite, ignore_if_exists } => {
                    if let Err(err) = create(path, *overwrite, *ignore_if_exists) {
                        failed.push(with_causes(&*err));
                    }
                }
                Change::Rename { from, to, overwrite, ignore_if_exists } => {
                    // Resolved before the move: afterwards there is nothing at `from` to find.
                    let from = canonical(from);
                    let moving = buffers.under(&from);
                    let replaced = buffers.under(to).into_iter().any(|(buffer_id, _)| {
                        !moving.iter().any(|(moved, _)| *moved == buffer_id)
                            && buffers
                                .get(buffer_id)
                                .is_some_and(|held| held.read().holds_whole_file())
                    });
                    // A buffer holding `to` would end up sharing its file with a moved one.
                    if replaced && (*overwrite || !to.exists()) {
                        failed
                            .push(format!("{} is open, so nothing is moved onto it", to.display()));
                        continue;
                    }
                    match rename(&from, to, *overwrite, *ignore_if_exists) {
                        Ok(true) => self.reopen_renamed(to, &moving, ctx),
                        Ok(false) => {}
                        Err(err) => failed.push(with_causes(&*err)),
                    }
                }
                Change::Delete { path, recursive, ignore_if_not_exists } => {
                    // Resolved before the delete: afterwards there is nothing there to find.
                    let path = canonical(path);
                    let held = buffers.under(&path).into_iter().map(|(id, _)| id).collect();
                    match delete(&path, *recursive, *ignore_if_not_exists) {
                        Ok(()) => self.close_deleted(&path, held, ctx),
                        Err(err) => failed.push(with_causes(&*err)),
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
        Ok(produced)
    }

    /// Removes the buffers `held` that a deleted file or directory leaves behind, and closes the
    /// ones a window still shows with the servers.
    pub(crate) fn close_deleted(
        &mut self,
        path: &Path,
        held: Vec<BufferId>,
        ctx: &mut CtxMut<'_, Global>,
    ) {
        let path = canonical(path);
        let mut holding: Vec<BufferId> = self
            .tracked
            .iter()
            .filter(|(_, tracked)| tracked.path.starts_with(&path))
            .map(|(id, _)| *id)
            .collect();
        holding.extend(held);
        holding.sort_unstable();
        holding.dedup();
        for buffer_id in holding {
            // A removed buffer is closed with the servers when its `BufferClosed` arrives.
            if let Err(err) = ctx.remove_buffer(buffer_id) {
                tracing::debug!(%buffer_id, "deleted file's buffer kept: {}", with_causes(&err));
                if let Err(err) = self.on_buffer_closed(&buffer_id) {
                    tracing::error!(
                        %buffer_id,
                        "closing a deleted file's buffer: {}",
                        with_causes(&*err)
                    );
                }
            }
        }
        self.diagnostics.forget_file(&path);
    }

    /// Points `moving` at their paths under `to` and reopens each tracked one.
    pub(crate) fn reopen_renamed(
        &mut self,
        to: &Path,
        moving: &[(BufferId, PathBuf)],
        ctx: &mut CtxMut<'_, Global>,
    ) {
        let to = canonical(to);
        let moves: Vec<(BufferId, PathBuf)> = moving
            .iter()
            .map(|(buffer_id, inside)| {
                let moved =
                    if inside.as_os_str().is_empty() { to.clone() } else { to.join(inside) };
                (*buffer_id, moved)
            })
            .collect();
        for (retarget, buffer) in ctx.retarget_buffers(&moves) {
            let buffer_id = retarget.buffer_id;
            let to = &retarget.to;
            let Some(tracked) = self.tracked.get_mut(&buffer_id) else { continue };
            let was = std::mem::replace(&mut tracked.path, to.clone());
            let old_uri = std::mem::replace(&mut tracked.uri, uri::from_path(to));
            // The record of what the servers hold moves with the name. Left behind, the old
            // path's entry is unreachable and the new one has none, so the next edit finds
            // nothing to describe a change against and resends the whole document.
            if let Some(held) = self.sent.remove(&was) {
                self.sent.insert(to.clone(), held);
            }
            // What the servers hold: an edit the buffer already has may still be queued for them.
            let (version, text) = match self.sent.get(to) {
                Some(held) => (held.version, held.text.clone()),
                None => {
                    let buffer = buffer.read();
                    (document_version(buffer.history().mutation_epoch()), buffer.rope().clone())
                }
            };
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
        self.settling.arm(ctx.dispatch());
    }
}

#[cfg(test)]
mod tests;
