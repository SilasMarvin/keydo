# keydo — language server worklist

Everything open in `keydo_lsp`, ordered by impact (how often a user hits it × how bad it is),
biggest first. A fix that lands in `keydo_core` lives in TODO.md even when the language server is
what needs it; items here name those by TODO number.

## Defects

- [x] 1. A dead server produces an error toast on every keystroke. Completion and signature help
  ask as the user types, and `ask`'s reply closure reports `RequestFailed::Disconnected` through
  `report_failure` each time; the `let _ = self.ask(..)` at those call sites only silences the
  synchronous "no server offers this". The fix is one "server exited" notice in its place:
  `servers/mod.rs` already dispatches `ServerStatusChanged` at the point of death.
- [x] 2. Malformed edits on the two mutating paths are swallowed, and the two disagree about how.
  `format::edits_of` is `Vec::deserialize(result).unwrap_or_default()`, so one unreadable edit
  in a formatting answer yields no edits and `format` skips the dispatch: the user presses
  format, nothing changes, nothing is said. `wire::workspace::text_edits` is
  `filter_map(|item| TextEdit::deserialize(item).ok())`, so one unreadable edit in a rename is
  dropped and the rest applied: renamed in nine places out of ten, silently. Partial application
  is worse than none, and `WorkspaceEdit::from_wire` already has an `Unusable::Unreadable` path.
  Both should refuse the whole set and report it the way a server error is reported.
- [x] 3. Hover is matched to its request by char offset alone (`ResolvedHover` carries the window
  and `asked_at`, no buffer), so an answer can land in a different buffer scrolled to the same
  offset. Carry the buffer id.
- [x] 4. The signature panel reads the editor's mode when the answer lands (`asked_in` in
  `on_signature_resolved`), so a `(` typed just before Esc can show the panel over normal mode.
  Completion had the same race and now anchors to `BufferEdit::typed_in`, the mode the text was
  typed in; the panel should do the same.
- [x] 5. Folded into TODO 14: `sent` being overwritten by a second buffer on an open path is one
  symptom of two buffers sharing one server document, and only sharing the buffer fixes it.
- [x] 6. `workspace/applyEdit` is answered `applied: true` once the edit is read, before the main
  loop applies it (`session.rs`). An edit dropped there is reported to the user, but the server
  believes it applied. A true answer needs the session to wait on a reply from the apply,
  including the `ApplyEdits` it queues. That last gap is closed: open buffers now take a
  workspace edit through `Buffer::apply` before the reply goes out.
- [x] 7. A code action's pending command matches `EditsLanded` by buffer and base epoch only
  (`PendingCommand::landed`). Another `ApplyEdits` measured at the same epoch -- a completion
  accepted, a format -- that lands first is taken for the action's own, and its real `Stale`
  report is then ignored. An id carried on `ApplyEditsArgs` would make the match exact.
  Resolved by windowless buffer edits: the command waits for the version its own edit produced.
- [x] 9. `pull_diagnostics` takes a fresh request id on every settle and never records it in
  `in_flight`, so nothing supersedes it. Against a server that never answers
  `textDocument/diagnostic`, each pause in typing leaks a `Session::pending` entry, and two
  concurrent pulls carry the same `previousResultId`. Fixed: a new pull cancels the last, and
  only the answer to the latest is folded (`in_flight_diagnostics`).
- [ ] 10. `read_message` gives up the connection on one non-UTF-8 byte in a header, where a bad
  body is skipped. Skipping a header risks desyncing mid-block, so it needs a deliberate fix.
- [ ] 11. A pure insert skips the `\r\n` guard in `wire::sync` (the `_ => start` arm). It can only
  be reached if something inserts between a `\r` and its `\n`.

- [ ] 27. A request waits until the server dies if writing to the server fails while its output
  stays open: the session only ends when the server's output closes, so nothing answers the
  requests queued behind the failed write.

## Completion

- [ ] 12. Pressing Esc and then going straight back into insert at the same cursor, before a slow
  server answers, can bring the list back: the question was never withdrawn, since core closed
  the list without the plugin hearing of it.
- [ ] 13. Backspacing over a trigger (the `.` in `foo.b`) closes the list and the next answer
  reopens it for `foo`. It ends in the right state; the flicker is the panel removing itself in
  settle without withdrawing its question.
- [ ] 14. Accepting from a list the buffer has moved past keeps additional edits that end before
  the name, assuming only this window typed since. Another window on the same buffer editing
  above the name can shift them.

## Performance and robustness

- [ ] 15. A rename writes closed files synchronously on the main loop; a large one freezes the UI
  for the duration.
- [ ] 16. `symbol.rs` takes a buffer lock inside a reply closure on the session task, which stalls
  that server's whole connection while it waits. Convert on the runner side.
- [ ] 17. `$/progress` dispatches a windowless `ServerStatusChanged` per tick, waking every plugin,
  widget and settle pass; rust-analyzer emits these at a high rate while indexing.

## Features and UI

- [ ] 18. `keydo_lsp` asks one server per feature: the first in the configured list that offers
  it (`LspPlugin::ask`). Helix fans every read-only query out to all of them and merges (goto,
  references, hover, code actions, symbols, inlay hints); only mutations go to one server. It
  bites hardest on code actions, where the canonical pairs are typescript-language-server +
  eslint and pyright + ruff: the linter carries the quickfixes, the type checker is listed first,
  and the fixes are never offered. The fix is an accumulator in `ask`, keyed by window and
  feature with a count of outstanding replies, each feature merging its own answer shape, and
  the failure modes (one server slow, one dead mid-flight, partial results) covered. Unifying
  `in_flight`, `in_flight_hints` and `in_flight_workspace_symbols` under one key belongs here.
- [ ] 19. Hover, the signature panel and the completion list all take the bottom-left corner, and
  completion and signature help are both up while an argument is typed. With two up the rects
  are identical and the later one covers the other. VS Code anchors these to the cursor and lets
  its layout place them; Helix keeps them on separate layers. Anchoring to the cursor is the fix,
  and it touches `hover.rs`, `signature.rs` and `completion.rs` alike.
- [ ] 20. The signature panel does not close when the cursor leaves a call without leaving the
  mode (arrow keys in insert, a click). Its settle sees the move but cannot tell where the call
  ends; only the server knows. Needs TODO 21, a cursor-moved event to re-ask on.
- [ ] 21. Hover cannot be scrolled. It is a render-only panel whose text is cut to 12 lines
  (`hover.rs`). Make it an overlay on the editor in normal mode with Ctrl+d and Ctrl+u bound, as
  Helix's popup does, and keep the full text.
- [ ] 22. Snippets in completion, once TODO 22 lands them in core: claim `snippetSupport`, hand
  the item's text to core, and remove `completion::filled_in`.
- [ ] 23. Make `keydo_lsp` configurable: how hover is shown, icons, where errors and info appear
  (top right or underline).
- [ ] 8. Waits on file watching in keydo. Claim `workspace.didChangeWatchedFiles`
  dynamic registration, keep the globs each server registers, and send every matching change on
  disk, our own writes included (a rename or code action writing a closed file). Claiming it
  without a watcher is worse than nothing: rust-analyzer then stops watching for itself. Until
  then servers that rely on the client (gopls, likely pyright) see no on-disk change at all.

## Comments

- [ ] 24. `wire::position` says `sync` widens a change it cannot express. Nothing widens; it
  returns `None` and the caller resends the whole document.

## Tests

- [ ] 25. Tests that do not discriminate:
  `a_diagnostic_whose_text_was_deleted_is_not_counted` fabricates `MarkFlags::INVALID` instead of
  deleting text, and `invalidate: true` in the diagnostics mark options has no coverage.
- [ ] 26. Untested: diagnostic marks surviving edits, and document sync. `on_buffer_opened`,
  `_edited` and `_saved` are wired in `lib.rs` and no test drives them. Plugin-level tests of
  widget decisions wait on TODO 17.
