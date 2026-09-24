# keydo — LSP stack worklist

Lives as long as the stack does: when the last of #32-#36 lands, whatever is still open here
moves to TODO.md and this file goes. Ordered by impact (how often a user hits it × how bad it
is), biggest first. The PR in brackets is where the fix lands; a fix below the top of the stack
means rebasing everything above it. Rebase once, after all downstack fixes.

## Defects

- [x] 1. Done as PR #37 (`view-layout`, off `main`). Still to do: rebase #31–#36 onto it.
  - #34's inlay hints move to a `LayoutProvider`.
  - #31's cursor diagnostic line stays a virtual line, emitted by a `LayoutProvider` from
    `LayoutContext::cursor` (as Helix does). Its colour comes from the `error`/`warning`/`info`/
    `hint` scopes, which every shipped theme defines as a foreground; `diagnostic.*` is the
    squiggle's underline and is the wrong scope for a message line.
  - Removed lines at the top of a file still draw below line 0 (a bug already on `main`).
  - Not fixed in #37: a move handled in the same input batch as an edit that widens the gutter
    measures at the old text width. Computing the width outside render needs
    `GutterRenderer::enabled` to stop taking the render `ViewContext`.
  - Deferred to TODO.md 14: virtual-line blocks taller than about two screens.
  Original note: [new PR under #31, then #34] Layout outside render ignores decorations. `j`/`k`
  ignore inlay hints (#34). `goto_window` (H/M/L), `scroll_view`, visual moves and render's
  own end-of-document clamp ignore virtual lines, which is live on `main` (git inline diff) and
  on by default from #31 (the diagnostic line at the cursor). Sites: `builtin_movements.rs`
  :78, :288, :340, :374 and `position.rs:177` (`softwrapped_dimensions`).
  Design after adversarial review:
  - `ViewLayout` (a `TextFormat` plus lowered layout decorations) with one constructor on
    `Document`. `TextAnnotations` can be constructed only inside `document/` and in tests.
  - Layout decorations are built for the whole file and never scoped to a range. Scoping is
    circular: render collects before it moves the view.
  - Layouts built for movement carry no selection, so a cursor-anchored virtual line is not
    part of them.
  - Pre-existing bugs fixed alongside:
    - `VirtLineReservation::reset_pos` (`decoration.rs:326`) counts the previous line's
      block a second time.
    - `visible_doc_lines` adds a virtual row offset to a line number (`mod.rs:201`).
    - `softwrapped_dimensions` walks from char 0 with no annotations.
  - Tests cover `goto_window`, `scroll_view`, `gj` over a virtual line, `G` followed by `j`,
    and `j` over a hint. Each test is mutation-checked.
- [ ] 2. [#33, #36, #31] A dead server produces an error toast on every keystroke. `ask`'s
  failure callback reports `Disconnected`. The comments at `lib.rs:439` and
  `completion.rs:456` claim this is suppressed. Suppressing it needs a single "server
  exited" notice in its place: `servers/mod.rs:243` already dispatches `ServerStatusChanged`
  at the point of death, and that is the hook.
- [x] 3. [#35] An action that carries a `command` and resolvable `data` loses its edit. The
  resolve branch (`code_action.rs:498`) is skipped whenever `command` is present.
- [x] 4. [#35] `perform` can do nothing and say nothing: `edit: None` plus an unparseable
  command returns `Ok(())` (`code_action.rs:541`). Related: the same `Err` is surfaced by
  different machinery from `apply_code_action` and from `on_code_action_resolved`.
- [ ] 5. [#33] The `open` check is global (`signature.rs:149`). A panel open in one window
  causes another window to be asked on an edit that was not a trigger.
- [ ] 6a. [#34] Inlay hints name a theme scope (`ThemedStyle`), and a scope no theme defines draws
  as ordinary text. Only `tokyonight` defines `ui.virtual.inlay-hint` and only `base16` defines
  bare `ui.virtual`, so hints would be invisible as hints in `noctis_bordo` and `noctis_lux`. Add
  the entry to both when #34 lands.
- [ ] 6. [#34] An older hint answer at the same mutation epoch still replaces the current
  hints (`inlay.rs:208-238`). The id check only clears bookkeeping and never returns. The test
  named for this case (`inlay.rs:284`) uses a future epoch and never reaches the id guard.
- [ ] 7. [#32] `sent` is overwritten even when the document was not re-announced
  (`lib.rs:292`). A second buffer on a path the servers already hold resets the diff base to
  its own text. This is a subcase of TODO 15 (two buffers, one server document), so it only
  bites when the first buffer has unsaved edits at the moment the second one opens.
- [ ] 8. [#32] A pure insert skips the `\r\n` guard (`sync.rs:52-68`, the `_ => start` arm).
  It can only be reached if something inserts between the `\r` and the `\n`.
- [ ] 9. [#33] The per-window fan-out cancels itself, because in-flight requests are keyed
  `(ServerKey, Feature)` with no window. It is latent today: every open makes a new buffer, so
  two windows never share a `BufferId`. It becomes reachable once TODO 10/15 lands.
- [x] 10. [#35] No test covers the two-way `workspace/applyEdit` contract (the request in
  and the `applied` reply out).

- [ ] 27. [#35] `workspace/applyEdit` is answered `applied: true` once the edit is read, before
  the main loop applies it (`session.rs`). An edit dropped there (a version the buffer passed,
  no focused editor) is reported to the user, but the server believes it applied. A true answer
  needs the session to wait on a reply from the apply, including the `ApplyEdits` it queues.

- [ ] 28. [#35] A code action's pending command matches `EditsLanded` by buffer and base epoch
  only (`code_action.rs`, `PendingCommand::landed`). Another `ApplyEdits` measured at the same
  epoch -- a completion accepted, a format -- that lands first is taken for the action's own,
  and its real `Stale` report is then ignored. An id carried on `ApplyEditsArgs` would make the
  match exact.

## Dead code and false comments (one pass, each rebased to its PR)

- [ ] 11. [#32] `position.rs:75` says `sync` widens a change. Nothing widens; it returns
  `None` and the caller resends the whole document.
- [ ] 12. [#33] Orphan doc line above `capabilities` (`lib.rs:166`).
- [ ] 13. [#34] `MarkNamespace::defaults()` override equals `MarkOptions::default()`
  (`inlay.rs:84-92`).
- [ ] 14. [#34] "three of the four shipped themes" (`decoration.rs:518`): only `base16`
  defines bare `ui.virtual`.
- [ ] 15. [#34] Module doc names "a click" (`inlay.rs:5`); no click path exists.
- [ ] 16. [#36] `BufferArgs` (`completion.rs:311`) is never referenced.

## Known, deliberately deferred

- #36: movement keys are dead while the completion list is open. This is TODO 21.
- Widgets created by a settle render before any settle pass sees them.
- Nothing detects a settle that never reaches a fixed point.

## Found in #31's final review, deferred to later PRs in the stack

- [ ] 17. [#31] `pull_diagnostics` (`diagnostic/mod.rs`) takes a fresh request id on every settle
  and never records it in `in_flight`, so nothing supersedes it. Against a server that never
  answers `textDocument/diagnostic`, each pause in typing leaks a `Session::pending` entry, and
  two concurrent pulls carry the same `previousResultId`. Fix with item 9, which already has to
  re-key in-flight requests per window.
- [ ] 18. [#31] `read_message` gives up the connection on one non-UTF-8 byte in a header, where a
  bad body is skipped. Skipping a header risks desyncing mid-block, so it needs a deliberate fix.
- [x] 19. Done on `lsp` (2a9795e). `in_flight` is keyed `(server, feature, window)` and a
  closing window cancels what it was waiting on. A window superseding its own request still
  hears nothing, which is deliberate. Item 9 is the #33 fan-out, still open.
- [ ] 20. [#31] Hover is matched to its request by char offset alone, so an answer can land in a
  different buffer scrolled to the same offset. Carry the buffer id in `ResolvedHover`.
- [ ] 21. [#31] A rename writes closed files synchronously on the main loop; a large one freezes
  the UI for the duration.
- [ ] 22. [#31] No panic isolation on the runner task: a panic in any handler or provider unwinds
  it and the editor freezes silently. The session task is now guarded; the runner is not.
- [ ] 23. [#31] `symbol.rs` takes a buffer lock inside a reply closure on the session task, which
  stalls that server's whole connection while it waits. Convert on the runner side.
- [ ] 24. [#31] `$/progress` dispatches a windowless `ServerStatusChanged` per tick, waking every
  plugin, widget and settle pass; rust-analyzer emits these at a high rate while indexing.
- [ ] 25. [#31] Tests that do not discriminate. Mostly done on `lsp` (eb46801): the whole suite
  was audited by mutation, 17 redundant tests went and 18 that passed while the code they name
  was broken were strengthened; `only_a_window_...` is renamed to say what it checks, and
  `the_frame_comes_from_elapsed_time` is now `a_frame_lasts_one_tick` against an injected
  `Duration`, so nothing sleeps on the wall clock. Still open:
  `a_diagnostic_whose_text_was_deleted_is_not_counted` fabricates `MarkFlags::INVALID` instead of
  deleting text, and `invalidate: true` (`diagnostic/mod.rs:212`) still has no coverage.
- [ ] 26. [#31] Untested behaviour worth covering. Done on `lsp`: `LspPlugin::ask` (8 tests in
  `ask_tests`), `transport::write_message` (framing asserted byte for byte), and separately
  `RenamePrompt::commit` and `apply_workspace_edit`, neither of which had any test. Still open:
  diagnostic marks surviving edits, and document sync -- `on_buffer_opened`/`_edited`/`_saved`
  are wired at `lib.rs:599-602` and none of the five tests in that file drive them.
