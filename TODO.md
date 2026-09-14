1. Fix janky movement when typing causes the screen to move to the right -- the cursor lags one character behind where it should be

2. Clearly define keydo invariants that are required to be followed by AI Agents -- what does a good change in keydo's repo look like -- what does a bad change look like

3. Stale-mode window in the runner -- handle_term classifies each key against the mode at arrival, but mode changes ride the queued bus, so keys batched behind a mode-changing keybind are classified under the old mode (typing "ij" fast can fire MoveLineDown instead of inserting j; a digit can be swallowed as a count then discarded by the mode reset instead of self-inserting). Fix is architectural: drain pending dispatches before classifying the next key, or re-stamp classification at execution

4. Allow for inline actions to have valid registry metadata so they can be discoverable via search, etc...

5. Evaluate range, selection, etc... that we took in from Helix -- what do we want to leave, what do we want to remove. Do we want things like `ensure_invariants`?

6. Evaluate methods taken from helix, what is unused and should be booted. 

7. Move some items not directly related to search out of the search plugin and into helix movement plugin (or wherver they belong) if they exist there otherwise remove -- we don't need new fancy search things

8. Reorganize the window module and make sure things are in appropriate files

9. CRITICAL: Decide if we need to remove the ExecutionContext trait and just have the ExecutionContext be a struct

10. Editor::selection isn't remapped across sibling views sharing one buffer -- apply_txn_to_buffer only ever updates the acting Editor's own selection, so any edit that shrinks the buffer (undo included) can leave a second Editor's stale selection past the new end, panicking in ropey's char_to_line/char_to_byte the next time that view renders or moves the cursor. Reproduced directly: two Editors on one buffer, one shrinks it, the other's selection then panics on char_to_line. Dormant today -- Window has a single main_widget slot, so nothing constructs two Editors on one buffer yet -- but must be fixed (remap every live view's selection through each committed changeset) before any split/multi-view feature ships

11. Refactor module structure to eliminate module_inception patterns in:
    - `crates/keydo_core/src/tui/widget/editor/` (rename `editor.rs` to avoid `editor::editor` nesting)
    - `crates/keydo_core/src/window/` (rename `window.rs` to avoid `window::window` nesting)
    This is a style/naming issue (code works fine), but idiomatic Rust avoids this redundant nesting

12. Reduce error type size by boxing large error variants:
    - `keydo_loader::config::ConfigError` (160+ bytes)
    - `keydo_loader::grammar::tools::GrammarToolsError` (160+ bytes)
    - `keydo_core::runtime::GlobalRuntimeError` (160+ bytes)
    - `keydo_core::theme::ThemeManagerError` (160+ bytes)
    Current impact: 31 clippy warnings, reduces stack usage and API clarity

13. Create type aliases for complex trait object types in:
    - `keymap.rs` (Arc<dyn Fn(...) -> ...> patterns)
    - `plugin/registrar.rs` (HashMap with complex listener types)
    - `action/registry.rs` (Arc<dyn Fn(...)> patterns)
    This improves readability and maintainability (10 clippy warnings)

14. Compute the cursor's screen position during the render pass instead of the separate `Document::cursor_position` walk. Today `render_text` and `cursor_position` are two independent geometry passes that must agree -- that's why a single `TextAnnotations`/virtual-line reservation is threaded through both. Keeping them in sync is a standing invariant every layout-affecting feature (virtual text, inlay hints, wrap modes) must maintain or the terminal cursor drifts off the drawn text. `Window::render` renders the focused widget before querying its `cursor()` in one synchronous pass (window.rs), so render can record the cursor's screen position (it already detects `cursor_found`) onto state and `Editor::cursor` can return it: one geometry pass, single source of truth, invariant gone. Also deletes the redundant anchor->cursor walk, the second `frame_decorations`, and the gutter-width recompute in the cursor path

15. One file open in two windows is two buffers here and one document to a language server -- each `kdc` client opens its own buffer for a path, but a server has exactly one document per URI, so only the first buffer sends `didOpen`. The server ends up holding whichever buffer edited last, the other window shows diagnostics computed against text it does not have, and editing in both makes their versions interleave. Verified, not theoretical. The fix is not in `keydo_lsp`: two views of one file should share a buffer, which lands on item 10 -- sharing the buffer is exactly what makes the unremapped sibling selection reachable, so 10 has to be fixed with it, not after it

16. Fold what every floating picker reimplements into `keydo_picker`:
    - `spawn_float` -- "build a `kdc --action` command, add the server and origin window, run it in a pane" -- is written out in seven plugins, and `mount` -- "make the widget, focus it, subscribe to `PickerRefresh`" -- in three. Moving them touches five plugins, which is why it is its own change
    - The file preview reads from disk, so a modified open file previews stale text at the right line number. `keydo_lsp`, `keydo_file_search` and the git pickers all have it
    - `ColumnSpec::header` is never rendered. Every picker passes column headers and no picker shows them

17. `keydo_lsp` and LSP disagree about what a line is. `position::char_to_position` takes its line number from ropey, whose default `unicode_lines` feature also breaks on `\u{b}`, `\u{c}`, `\u{85}` and the Unicode line and paragraph separators; LSP counts only `\n`, `\r\n` and `\r`. Every position the plugin sends or resolves is off by however many of those appear earlier in the file, which for source code is almost always none. `position::traverse` already walks by LSP's rule and its doc says why, so the two sit in one file disagreeing. Fixing it inside the plugin costs an O(n) scan per conversion; dropping ropey's `unicode_lines` feature workspace-wide leaves `cr_lines` counting exactly what LSP counts, but changes what the whole editor calls a line

18. Whether an event reaches one window or every window is invisible in the typing -- `on::<E>()` reads the same for both and the handler signature is identical. Only `KeydoEvent::addressed_to` decides, and 31 of the 32 events in the tree take the `None` default. A plugin handler can tell at runtime, since an unaddressed event runs it once with no window; a widget cannot, because an unaddressed event is dispatched once per window and `ctx.window_id()` is its own window either way. `PickerRefresh` carries an empty payload, so every picker widget in every window wakes on any picker's refresh with nothing to filter on

19. The signature panel only closes when a server answers "not in a call", and it is only asked while the buffer is being edited. Stop typing, leave insert mode and move the cursor elsewhere and the panel stays up showing the call you left. Hover closes because `HoverPanel` holds the offset it was asked at and checks it as it renders, which is the wrong rule here -- the cursor moves constantly while arguments are typed. Closing on leaving the call needs the call's span, which `textDocument/signatureHelp` does not send, or a cursor-moved event, which the editor does not have: every event in `keydo_core` is about a buffer or a window

20. Rough edges in `keydo_lsp`, each verified rather than suspected:
    - Goto's column is the server's UTF-16 column used as a character column. They agree for ASCII, which is where definitions overwhelmingly land; converting properly needs the target file's text, which is not open at that point
    - If two attached servers both offer formatting the first is used, and "first" is the order they appear in `languages.toml` rather than a preference anyone expressed
    - A server that fails to start is retried on the next buffer open, with no backoff and no memory of having failed
    - One diagnostic found on both channels is shown twice. rust-analyzer answers a pull with its own analysis and pushes what `cargo check` found, and a type error is found by both front ends: two marks on one span, and a count of 2 for one mistake. helix shows both and has no dedupe anywhere in its tree, which is why this ships as it is
    - A pushed diagnostic outlives the mistake it describes, because `cargo check` only runs on save. Taking the "Import `HashMap`" action inserts the `use` and the `cannot find type` error stays until the file is saved
    - A workspace symbol that will not say where it is is dropped. The newer `WorkspaceSymbol` may name only a file and wait for `workspaceSymbol/resolve`; nothing resolves those, and a row that cannot be jumped to is worse than no row
    - A document symbol's nesting is not shown. The tree is flattened into file order, and indentation -- the obvious answer -- is wrong the moment the list is filtered
    - A snippet goes in with its defaults and no way to move between them. `snippetSupport` is deliberately not claimed, so servers send templates they would otherwise have simplified
    - Hover, signature help and the completion list are all drawn bottom-left rather than at the cursor: `Floatable::floating_area` is handed a `Rect` and nothing else. Giving a floating widget the context the rest of the render path has would move all three
    - A code action's `context.diagnostics` are the ranges the server last published, not the
      marks on screen. The marks move with every edit; the published ranges only change when
      that stream speaks again, which for the `cargo check` channel is on save. Edit above a
      diagnostic and ask for actions on it and the server is handed an empty context, so it
      offers no quickfix for the error under the cursor. Fixing it means serializing the marks
      back to wire ranges, which is a design question rather than a one-liner
    - A server that never sends `$/progress` and never sends rust-analyzer's
      `experimental/serverStatus` stays `Loading` forever, so its panel never goes away. Ready is
      only reachable from those two, and `initialize` does not say which a server will use —
      measured: rust-analyzer does not echo `serverStatusNotification` in its result. Nothing
      functional hangs on it, since a server is asked for what it owes the moment its
      capabilities are known rather than when it reports itself ready
    - `Servers::request` says `false` when the session has ended, and five callers drop it, so
      the key does nothing with nothing said. `ask` is the one that turns it into a message
    - Formatting measured against a version the buffer has passed is dropped with only a debug
      line, where the same condition in `apply_workspace_edit` is reported to the user
    - Two servers on one buffer both answer a question, so two pickers open or two jumps happen. The in-flight slot is per (server, feature) and supersedes only that server's own previous question
