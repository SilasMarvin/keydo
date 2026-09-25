# Implementation Plan: Editing a Buffer Without a Window

## Approach

Text changes get one code path, owned by `Buffer`. The buffer half of
`Editor::apply_prepared_edit` / `undo` / `redo` (editor.rs:150-267, `apply_txn_to_buffer` at
editor.rs:270-304) moves into `Buffer`. `Editor` keeps view state (selection,
`selection_history`, `coalesce_state`) and calls into the buffer. A public `Buffer::apply` lets a
plugin edit any open buffer synchronously, with no window involved.

Every other editor showing an edited buffer is moved through the edit by the runner, which
already drains every buffer's edits, in order, after every message
(`flush_buffer_events`, runner.rs:1209-1220, called at runner.rs:397, 407, 441, 454, 468). That
is also TODO 10's fix.

`keydo_lsp` applies workspace edits to open buffers inside `put_workspace_edit`, knows the outcome
before it returns, and drops the landing machinery. Formatting and completion accept stay on the
editor-level `ApplyEdits` action.

## Current code, as it bears on this

- Stale check compares `base_revision` and `base_epoch` (editor.rs:161). The epoch alone
  determines the text: every move of `History::current` bumps it (history.rs:140, 157, 248, 273,
  318), and reload bumps it (core.rs:457 via history.rs:221).
- `record_edit(changes, window: WindowId, typed_in)` is `pub(crate)` (core.rs:390-403) and is
  called after every commit, undo and redo (editor.rs:192, 237, 264). The only other text writer
  is reload (core.rs:456), which records nothing and runs alone in the `RefreshBuffer` /
  `RefreshAll` actions (keydo_core_actions/src/refresh.rs:50, 61). The save task off the runner
  writes metadata only (save.rs:145-147). Direct `rope` assignments exist only in tests
  (editor.rs:938, 958; document/mod.rs:1021).
- Syntax update needs a `&Loader` (editor.rs:294). Plugins reach it as
  `ctx.runtime().syntax_loader()` (runtime.rs:62); `Loader: Default` (syntax/mod.rs:316).
- Plugins cannot reach an `Editor` mutably (window/ops.rs:291-313), which is why server edits go
  through the `ApplyEdits` widget action (apply.rs:195-217, dispatched at apply.rs:531-570 only to
  windows whose focused widget is an editor on that buffer).
- A mapping precondition: `ChangeSet::update_positions` panics on a position past the changeset's
  input length (transaction.rs:503). `Selection::map` (selection.rs:453) goes through it.
- Settles clamp the selection against the current rope (`Document::settle`,
  document/mod.rs:873-879) and normalize it (`Editor::settle`, editor.rs:322-333). They run
  inside a unit of work, before its flush: every windowless event settles every window
  (runner.rs:1143-1161), and each window-addressed unit settles its window (runner.rs:650, 790,
  1059). The end-of-message pass settles `written_to` (runner.rs:474-494).

## Core API

`crates/keydo_core/src/buffer/core.rs`:

```rust
#[derive(Debug, Snafu, PartialEq, Eq)]
pub enum EditRejected {
    /// The changes change nothing.
    Empty,
    /// The buffer moved past the epoch the changes were measured at.
    Stale { base_epoch: u64, epoch: u64 },
    /// The changes do not fit the rope (length mismatch).
    DoesNotFit,
}

pub(crate) struct Committed {
    pub revision: RevisionId,
    pub epoch: u64,
}

impl Buffer {
    /// Applies `changes`, measured at `base_epoch`, as its own undo step that no window made.
    /// Returns the epoch the edit produced; exactly one `EditedBuffer` carries that version.
    ///
    /// Editors showing this buffer keep a selection for the old text until the runner moves
    /// them, at the next settle or the end of the unit of work. Code in the same handler must
    /// not read an editor's positions against the new text, set its selection, or open a new
    /// editor on this buffer.
    pub fn apply(
        &mut self,
        changes: &ChangeSet,
        base_epoch: u64,
        loader: &Loader,
    ) -> Result<u64, EditRejected>;

    /// The one path that changes text through history: `apply_txn_to_buffer` +
    /// `commit_revision` + `set_undo_salvage` + `record_edit`, in that order (editor.rs:166-192).
    /// Ignores `txn.selection()`; the editor reads it. `coalesce` is ignored when `window` is None.
    pub(crate) fn commit(
        &mut self,
        txn: &Transaction,
        base_epoch: u64,
        window: Option<WindowId>,
        typed_in: Option<ModeId>,
        coalesce: bool,
        loader: &Loader,
    ) -> Result<Committed, EditRejected>;

    /// Undo/redo the current step. `None` at the root/head or when the inversion does not fit.
    /// Returns the revision undone (redo: moved into), which keys `selection_history`, and the
    /// changes applied, which the editor maps its selection through when it has no recorded one.
    pub(crate) fn undo(&mut self, window: WindowId, loader: &Loader)
        -> Option<(RevisionId, ChangeSet)>;
    pub(crate) fn redo(&mut self, window: WindowId, loader: &Loader)
        -> Option<(RevisionId, ChangeSet)>;
}
```

`apply` takes a `ChangeSet`, not a `Transaction`: a buffer has no selection to set.
`PreparedEdit::base_revision` and `EditorView::revision` (movement.rs:13, 90) go, so `commit` has
one staleness rule, by epoch.

`BufferEdit::window` becomes `Option<WindowId>`: the window of the editor that made the edit,
`None` when no window made it. `typed_in.is_some()` implies `window.is_some()`. This is a
documented invariant that only core upholds: `record_edit` is `pub(crate)`, and `apply` passes
`None` for both.

## Moving other editors through an edit

### Mechanism

The runner splits draining from announcing:

```rust
/// Drains every buffer's new edits and moves each other editor showing it through them, in order.
fn follow_edits(&mut self);
/// `follow_edits`, then dispatches what it drained (`self.unannounced`) and closed buffers.
fn flush_buffer_events(&mut self);
```

`follow_edits` takes each buffer's `take_pending_edits()` (core.rs:406), and for each edit, in
order, calls `window.follow_edit(&edit)` on every window (over `self.windows.ids()` with
`get_mut`, runner.rs:253-281), inserting into `written_to` each window that moved so the
end-of-message pass settles and repaints it (runner.rs:474-494). The drained edits go into a
new `unannounced: Vec<BufferEdit>` field, which `flush_buffer_events` dispatches at the same
points as today. `EditedBuffer` timing is unchanged.

`follow_edits` also runs at the top of each pass in `settle_widgets` (runner.rs:574-595). That is
required: without it, a server edit made in a windowless handler is followed by every window's
settle (runner.rs:1161) before the flush, which clamps a sibling's cursor to the new length and
the flush then maps that clamped cursor through the deletion again. Example: `"hello world"`,
cursor at 10, server deletes 0..6. Mapping alone gives 4. Clamp-then-map gives 0. A normalize
that widens a point cursor past the old length would panic in `update_positions`.

### Reaching the editor

`Window`'s main-widget slot (window.rs:288) and `widget_any_mut` (window.rs:815) are crate-private,
and the runner is another crate. So `keydo_core` gets:

```rust
impl Window {
    /// Moves this window's editor through an edit another window or no window made.
    /// Returns whether it moved.
    pub fn follow_edit(&mut self, edit: &BufferEdit) -> bool;
}
```

It returns `false` unless `self.active_buffer_id == Some(edit.buffer_id)` and
`edit.window != Some(self.id)`. It then downcasts the main slot to `Editor` and calls
`editor.document.follow(&edit.changes)`. The slot is empty only while its widget is detached
(window.rs:280-286). `follow_edits` runs only from the runner's top level, where nothing is
detached.

`Document::follow(&mut self, changes: &ChangeSet)` maps the selection with `Selection::map`, and
maps the view anchor with `Assoc::Before`, as Helix does
(helix-view/src/document.rs:1483-1495). The anchor is clamped to `changes.len()` before mapping
(new `pub(crate)` accessor on the existing field, transaction.rs:81). The anchor is advisory:
the author's own edit never maps it (editor.rs:174 maps only the selection), and render clamps it
(document/mod.rs:800). So it can exceed the input length where the selection cannot.

### Identifying the editor that made the edit

`edit.window == Some(window.id)` is exact. `Editor::new` and `Editor::with_selection` are
`pub(crate)` (editor.rs:84, 99). Their only non-test callers are
`Window::new_with_active_buffer` (window.rs:361) and `set_active_buffer_inner`
(window.rs:1048-1049). Both install the editor as the window's main widget and pass the
window's own id. Docked and floating widgets are never editors. The picker preview's bare
`Document` shows a buffer it inserted for itself (keydo_picker/src/preview/file.rs:260-275).
`active_buffer_id` is `Some` only for an editor main widget, since `set_main_widget` clears it
(window.rs:1067-1073). So a window has at most one editor, the author's editor is the one in
`edit.window`, and it has already moved its own selection (editor.rs:174, 225, 254).

### Why `Selection::map` only sees a selection valid for the changeset's input

The claim is that when `follow` maps editor E through edit `e`, E's selection is valid for the
text `e` was applied to.

- The drained edits chain. Every text change is recorded, in order, by the call that made it
  (above). Reload records nothing, but no unit both reloads and edits, so no drain straddles a
  reload. A reload does leave another window's selection unclamped until its next settle:
  `RefreshAll` in window W reloads the buffer E shows and settles only W (runner.rs:650). A server
  edit to that buffer applied before E settles would hand `Selection::map` positions past the
  input's end, which panics (transaction.rs:503). So `Document::follow` clamps the selection to
  `changes.len()` before mapping, as it does the anchor; on a valid selection that is a no-op, and
  after a reload it is what E's settle would have done. Edit `k`'s input is edit `k-1`'s output, and the first edit's input is the text as of
  the previous `follow_edits`.
- After a `follow_edits`, E's selection is valid for the current text, by induction.
- Between two `follow_edits`, E's selection is written by:
  1. Settles. Each settle pass now starts with `follow_edits`.
  2. E's own window. E's own edits are skipped. Its moves and edits run in units addressed to its
     window, and those follow the previous unit's flush. The one caller of `Buffer::apply`,
     `put_workspace_edit`, runs from windowless handlers (lib.rs:793, 794, 797) or the code-action
     picker action (code_action.rs:625), and each is followed by a settle before any editor
     input runs.
  3. Code in the handler that called `Buffer::apply`, writing an editor on that buffer or
     creating one. No caller does this: `put_workspace_edit` otherwise only touches files,
     `reopen_renamed` and `close_deleted` (apply.rs:573-595). This is the documented rule on
     `Buffer::apply`.

## Undo and coalescing after a buffer-level edit

A buffer-level edit is an ordinary revision in the shared history. No editor has a
`selection_history` entry for it, so undo falls back to mapping the current selection through the
inversion (editor.rs:222-225). The selection is valid for that input because the edit was
followed in an earlier unit. Further undos reach the editor's own revisions, whose recorded
selections match because history restores the text exactly.

Coalescing needs no new code. `CoalesceState.epoch` (editor.rs:78-81) no longer equals the
buffer's epoch after any other edit (editor.rs:168-170), and `commit` never coalesces a
windowless edit.

## Consumers of `BufferEdit::window`

| Consumer | Use | With `None` |
|---|---|---|
| `completion.rs:417` `maybe_ask_for_completion` | window whose list to open/refresh | Return. `worth_completing` is already false (`typed_in` is `None`, completion.rs:397). |
| `signature.rs:181` `maybe_ask_for_signature` | window whose panel to re-ask | Return. An open panel keeps its last answer until the next edit or move in its window. |
| Tests: `completion.rs:678`, `lib.rs:1029`, `editor.rs:543` | construct / assert | `Some(..)`. |

`describe_edit` (lib.rs:401), `hear_edit_for_command` (code_action.rs:680) and `keydo_git` use
only `buffer_id`, `version`, `changes`.

## keydo_lsp

### Synchronous apply, today's structure

`put_workspace_edit` (apply.rs:455-608) keeps its shape. Closed files are planned up front and
refused all-or-nothing as today (apply.rs:462-491). Changes are then processed in document order.
Per-buffer independence, failure collection and the toast (apply.rs:596-606) stay. The only
change is inside the open-buffer arm (apply.rs:512-570): the JSON round trip, `ActionRequest` and
window loop go. For each open buffer, under one write guard:

1. Resolve `base_epoch` as today (apply.rs:514-523).
2. Compute `changes(rope, line_ending, edits)` (apply.rs:51-70). `None` records today's "the
   server's edits do not fit {path}".
3. Call `buffer.apply(&changeset, base_epoch, loader)`:
   - `Ok(epoch)` records `produced.insert(id, epoch)`.
   - `Err(Empty)` records no entry and no failure (today's `Unchanged`).
   - `Err(Stale)` records today's "changed while the server worked" failure. The plugin also
     compares epochs before computing ranges, as today, only so a stale edit whose ranges no
     longer fit is reported as changed rather than as not fitting; `apply` is what enforces it.
   - Any other error records a failure.

It returns `Result<HashMap<BufferId, u64>, String>`, where each value is the epoch the edit
produced.

### Where the loader comes from

The test `Ctx` leaves `runtime()` unimplemented (apply.rs:1286-1288; TODO 17). So the body moves
into functions that take handles, not `ctx`:

```rust
fn put_edit(&mut self, resolved: &ResolvedEdit, buffers: &BufferStore, dispatch: &DispatchBus,
            loader: &Loader) -> Result<HashMap<BufferId, u64>, String>;
/// `put_edit`, then the reply if the server is waiting on one.
fn answer_edit(&mut self, resolved: &ResolvedEdit, buffers: &BufferStore, dispatch: &DispatchBus,
               loader: &Loader);
```

`apply_workspace_edit` (the handler at lib.rs:794, 797) calls `answer_edit` with `ctx.buffers()`,
`ctx.dispatch()` and `ctx.runtime().syntax_loader()`. `perform` (code_action.rs:662) calls
`put_edit` the same way. Nothing else in the body needed `ctx`: `reopen_renamed` already takes
`buffers` and `dispatch`, and the window loop and action registry go. The test helpers `apply` and
`answers` (apply.rs:1318-1329, 1435-1447) call `answer_edit(&resolved, &ctx.buffers,
&ctx.dispatch, &Loader::default())`, so the reply tests at apply.rs:1450-1487 keep working
unchanged.

### Consequences

- The `applyEdit` answer is the true outcome. The comment at apply.rs:445-446 goes.
- Any open buffer on the path is edited, shown or not. "Not in a focused editor" and the hang
  when a window switched buffer or closed both go.
- `PendingCommand::awaiting` becomes `HashMap<BufferId, u64>` of produced epochs, and
  `heard(buffer, version)` removes an entry when `version` equals it. A produced epoch belongs to
  exactly one edit, so LSP-WORKLIST 7's mix-up cannot happen. `PendingCommand` still exists
  because `didChange` goes out only after the flush dispatches `EditedBuffer` (runner.rs:1209-1215).
- `ApplyEdits` stays in apply.rs for format (format.rs:146) and completion (completion.rs:604).
  Neither references `EditsLanded`: only lib.rs:795 and code_action.rs:687-696 do. Without the
  landing, `apply_edits` (apply.rs:329-375) applies `Planned::Apply`, logs a `false` from
  `apply_change` at debug, returns `Done` for `NotMine`, `Unchanged` and `Stale`, and keeps the
  toast for `Refused`. `plan`, `Planned` and `whole_document_cursor` are unchanged.

### Rename after an edit to the same open buffer

This is the one new ordering bug. Take `[Edits a.rs, Rename a.rs -> b.rs]`, the shape a module
rename takes:

1. The edit now commits at epoch `e+1` before the rename runs.
2. `reopen_renamed` sends `didOpen(b.rs, version e+1, text = the live rope, already edited)`
   (apply.rs:655-666) and moves `sent`, which still holds the pre-edit text (apply.rs:644-646).
3. At the flush, `EditedBuffer(e+1)` reaches `describe_edit` (lib.rs:401-454), which describes the
   step from `sent` and sends the same change again. An incremental server applies it twice.

Today `ApplyEdits` lands after the rename, so `didOpen` carries the pre-edit text.

Invariant: `sent[path]` is the text and version the servers hold for that path. Every `didOpen`
and `didChange` for a tracked buffer is built from it and updates it. A server therefore never
receives an edit it already holds.

Fix: `sent: HashMap<PathBuf, Held>`, with `struct Held { text: Rope, version: i64 }`, written at
the three places that send (lib.rs:312, 452, 521). `reopen_renamed` sends `didOpen` with the
moved `Held`'s text and version instead of the live rope and epoch, and falls back to those only
when nothing is held. The queued `didChange(e+1)` then applies on top of the reopened text.

The alternative is to reopen with the live text and have `describe_edit` skip versions the server
already holds. It needs the stored version too, and it compares one buffer's epoch against a
per-path record. With two buffers on one path (TODO 14), that would drop a real edit.

## Behaviour changes users see

- After a server edit, an open hover or completion list in a window showing that buffer may
  close: the cursor moves, and `asked_at` / `start` are not mapped (hover.rs:236-241,
  completion.rs:1113-1122).
- Undo after a server edit maps the cursor back through the inversion. It does not restore an
  exact recorded selection.
- A server edit reaches every open buffer on its path, including ones in no editor or in an
  unfocused one. Every other window showing an edited buffer now follows the edit (TODO 10).

## Files to Edit

| File | Change |
|---|---|
| `crates/keydo_core/src/buffer/core.rs` | `EditRejected`, `Committed`, `apply`, `commit`, `undo`, `redo`; `record_edit(window: Option<WindowId>, ..)` |
| `crates/keydo_core/src/buffer/events.rs` | `window: Option<WindowId>` and its doc |
| `crates/keydo_core/src/tui/widget/editor/editor.rs` | Delegate to `Buffer`; delete `apply_txn_to_buffer` |
| `crates/keydo_core/src/tui/widget/editor/movement.rs` | Drop `base_revision`, `EditorView::revision` |
| `crates/keydo_core/src/tui/widget/document/mod.rs` | `Document::follow` |
| `crates/keydo_core/src/transaction.rs` | `pub(crate) fn len(&self)` on `ChangeSet` |
| `crates/keydo_core/src/window/window.rs` | `Window::follow_edit` |
| `crates/keydo/src/server/runner.rs` | `follow_edits`, `unannounced`, `flush_buffer_events(&mut self)`, follow at the top of each settle pass |
| `plugins/keydo_lsp/src/apply.rs` | `put_edit` / `answer_edit`; synchronous open-buffer arm; landing removed from `apply_edits`; `reopen_renamed` reopens with `Held` |
| `plugins/keydo_lsp/src/lib.rs` | `Held`; drop `EditsLanded` registration (lib.rs:795); test fixture |
| `plugins/keydo_lsp/src/code_action.rs` | `PendingCommand` by produced epoch; `perform` calls `put_edit` |
| `plugins/keydo_lsp/src/completion.rs`, `signature.rs` | Return on `window == None`; test fixture |
| `TODO.md`, `LSP-WORKLIST.md` | Remove TODO 10; close LSP-WORKLIST 7; amend 6 |

## Steps

Each step passes `mise run //:check` and `mise test`.

### Step 1: `BufferEdit::window` becomes `Option`

The editor passes `Some(self.window)`. Completion and signature return on `None`. No behaviour
change. `an_edit_carries_its_editors_window_and_whether_it_was_typed` (editor.rs:519) asserts
`Some(WINDOW)`. The lsp fixtures are updated.

### Step 2: `Buffer::commit` / `apply` / `undo` / `redo`

Move the buffer half out of `Editor`, and delete `base_revision`. Every existing editor test
passes unchanged in meaning. New tests:

- core.rs: `apply_commits_history_marks_and_announces_without_a_window` (`window == None`,
  version is the returned epoch).
- core.rs: `apply_rejects_a_stale_base_epoch_and_changes_nothing`.
- core.rs: `apply_rejects_changes_that_do_not_fit_and_changes_nothing`.
- core.rs: `apply_of_nothing_is_empty_and_announces_nothing`.
- editor.rs: `a_buffer_edit_breaks_an_editors_typing_coalesce`.

### Step 3: The runner moves other editors through each edit (TODO 10)

`Document::follow`, `Window::follow_edit`, `follow_edits` and the settle-pass call.

- window.rs: `a_sibling_view_survives_a_shrink_past_its_cursor`. Two windows are opened with
  `Window::new_with_active_buffer` on one `"hello world"` buffer (test env at window.rs:2164).
  B's cursor is set to 11, and A's editor deletes 0..8 via `apply_change`. The test drains
  `take_pending_edits()` and calls `follow_edit` on both windows, then reads B's
  `selection().primary().cursor(rope)`. That read panics in ropey unless `follow_edit` moved B
  to 3. The test also asserts A's call returns `false` and leaves A's selection alone.
- window.rs: `a_sibling_view_anchor_follows_an_edit_above_it`.
- runner.rs: `an_edit_is_followed_before_a_window_settles`. Two windows on a `"d"` buffer, both at
  0. `Buffer::apply` inserts `"hello worl"` at 0, then `flush_buffer_events()` runs, leaving both
  at 10. `Buffer::apply` deletes 0..6, then `settle_widgets(b)` runs. B's cursor, read through
  `WindowView::new(..).main_ref::<Editor>()`, is 4. With following only at the flush it is 0.
- runner.rs: `every_window_showing_an_edited_buffer_is_marked_and_each_edit_announced_once`.
- document: `a_selection_past_the_end_after_a_reload_is_clamped_then_followed` (selection at 10,
  rope replaced by `"hi\n"`, then an insert at 0 of `"x"`: `follow` leaves the cursor at 4, not a
  panic).
- editor.rs: `undo_of_a_buffer_edit_maps_the_editors_selection_back`.
- editor.rs: `undo_past_a_buffer_edit_restores_the_editors_own_selection`.

### Step 4: keydo_lsp applies workspace edits synchronously

The synchronous open-buffer arm, `put_edit` / `answer_edit`, `PendingCommand` by produced epoch,
landing removal, and `Held`. New tests, using `Loader::default()`:

- apply.rs: `an_open_buffer_takes_the_edit_before_put_returns`, where the returned epoch is
  base + 1.
- apply.rs: `an_open_buffer_no_window_shows_is_edited`, replacing the "not in a focused editor"
  expectation at apply.rs:1428.
- apply.rs: `a_stale_open_buffer_is_reported_and_another_is_still_edited`.
- apply.rs: `an_edit_that_changes_an_open_buffer_not_at_all_is_not_a_failure`.
- apply.rs: `a_server_is_told_applied_only_after_the_open_buffer_changed`.
- apply.rs: `a_server_is_told_not_applied_when_an_open_buffer_moved_on`.
- lib.rs: `an_edit_made_before_its_file_is_renamed_reaches_the_server_once`. A tracked open
  `a.rs` in a tempdir has an incremental server and `sent` = `Held(text, 0)`. The workspace edit
  is `[insert "mut " at (0,4), Rename a.rs -> b.rs]`, applied with `put_edit`. Each drained edit
  goes to `describe_edit`, and the notices are replayed into a server copy as lib.rs:1034-1056
  does. The copy must equal `"let mut count = 1;\n"`, and the `didOpen` version must be below the
  `didChange` version. The edit is an insertion because a double-applied equal-length replacement
  would not show the bug.
- code_action.rs: `a_command_waits_for_the_version_its_own_edit_produced`.
- code_action.rs: `another_version_of_the_same_buffer_is_not_taken_for_the_actions_edit`.

### Step 5: Docs

Remove TODO 10. Close LSP-WORKLIST 7. Amend 6.

## Deleted

- `apply_txn_to_buffer` (editor.rs:270-304), `PreparedEdit::base_revision`, `EditorView::revision`.
- `EditsLanded`, `Landing`, `Landed` (apply.rs:251-266), and the landing dispatch in `apply_edits`.
- `on_edits_landed` (code_action.rs:687-696) and its registration (lib.rs:795).
- `PendingCommand::landed`, `Awaiting`, `Heard::Missed` and its arm (code_action.rs:212-260,
  706-713).
- The tests at code_action.rs:957-985, rewritten per step 4.
- In `put_workspace_edit`: the JSON round trip, `ActionRequest` and window loop (apply.rs:505-570).

## Not addressed

- The `applyEdit` reply goes out before the `didChange`, as today. It has not been seen to cause
  a failure.
- Several buffers on one path, each edited, still share one `sent` (TODO 14).
- Reload still clamps selections rather than mapping them (in settle, and in `follow` when a
  server edit lands first).
- `reannounce` (lib.rs:361-386) sends the live rope without consulting `sent`. It has the same
  shape as the rename bug, but predates this change, since editor edits queue the same way.
- Formatting stays editor-level, so an answer for a window that has since switched buffer is
  still dropped.

## Open question

1. **Guard rule 3 structurally?** A `followed_to: u64` on `Document`, set at build, on
   `set_selection` and after the editor's own commit, would let `follow_edits` skip edits the view
   already reflects. That would make rule 3 safe rather than documented, and replace the
   window-id author check. No caller breaks rule 3 today. Recommendation: do not add it now;
   revisit if a second caller of `Buffer::apply` appears.

## Argued against

**Keep everything editor-level; fix item 7 with an id on `ApplyEditsArgs` and answer `applyEdit`
from the landing.** This is a smaller diff. It still cannot edit a buffer no focused editor
shows, still multiplies landings per window, and still hangs when the window switches buffer or
closes. What it changed: completion and format stay editor-level, because those are acts of one
window.

**An edit log on `Buffer` plus a per-view `synced_epoch`, synced at render, settle, input and
edit (the previous revision).** Rejected, because the runner already sees every edit, in order,
before any view is read, so mapping there needs no log. It saves `edit_log.rs`, a capacity bound
and its `Lost -> clamp` fallback, `set_selection` stamping, and five call sites on hot paths. The
cost is that views are current only at settle and unit boundaries. That makes rule 3 a documented
constraint, and it is why following must also run at the top of each settle pass.

**Selections in the buffer, keyed by view, mapped on every apply (Helix).** This has no lag. But
`Document::selection()` hands out `&Selection` without a lock and is read everywhere. The buffer
would also need a registry of live views, and editors are recreated on every buffer switch
(window.rs:1030-1058).

**Completion buffer-level too, since mapping yields the same cursor.** It would lose the window on
the announcement, the editor's exact undo selection, and the drop when the window moved on.
