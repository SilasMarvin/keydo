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

14. Virtual-line blocks taller than about two screens can't be fully shown -- the cursor must stay on screen on a text row, so a view shows at most `height - 1 - scrolloff` rows of a block from the line above it and as many from the line below, and the middle of a taller block (a large git deletion with the inline diff on) is never drawn. A block after the last line is worse: `softwrapped_dimensions` and the end-of-document clamp don't count its rows, and even counted only `height - 1 - scrolloff` of them are reachable. Helix has the same limit and sidesteps it by capping its one provider (inline diagnostics). Candidate fix: cap each block when `ViewLayout` is lowered to the rows the last frame's height and scrolloff can reach, ending it with a themed "N more lines" row -- core is the only place that knows the viewport, so a provider can't cap correctly itself

15. One file open in two windows is two buffers here and one document to a language server -- each `kdc` client opens its own buffer for a path, but a server has exactly one document per URI, so only the first buffer sends `didOpen`. The server ends up holding whichever buffer edited last, the other window shows diagnostics computed against text it does not have, and editing in both makes their versions interleave. Verified, not theoretical. The fix is not in `keydo_lsp`: two views of one file should share a buffer, which lands on item 10 -- sharing the buffer is exactly what makes the unremapped sibling selection reachable, so 10 has to be fixed with it, not after it

16. Fold what every floating picker reimplements into `keydo_picker`:
    - `spawn_float` -- "build a `kdc --action` command, add the server and origin window, run it in a pane" -- is written out in seven plugins, and `mount` -- "make the widget, focus it, subscribe to `PickerRefresh`" -- in three. Moving them touches five plugins, which is why it is its own change
    - The file preview reads from disk, so a modified open file previews stale text at the right line number. `keydo_lsp`, `keydo_file_search` and the git pickers all have it
    - `ColumnSpec::header` is never rendered. Every picker passes column headers and no picker shows them

17. `keydo_lsp` and LSP disagree about what a line is. `position::char_to_position` takes its line number from ropey, whose default `unicode_lines` feature also breaks on `\u{b}`, `\u{c}`, `\u{85}` and the Unicode line and paragraph separators; LSP counts only `\n`, `\r\n` and `\r`. Every position the plugin sends or resolves is off by however many of those appear earlier in the file, which for source code is almost always none. `position::traverse` already walks by LSP's rule and its doc says why, so the two sit in one file disagreeing. Fixing it inside the plugin costs an O(n) scan per conversion; dropping ropey's `unicode_lines` feature workspace-wide leaves `cr_lines` counting exactly what LSP counts, but changes what the whole editor calls a line

18. Whether an event reaches one window or every window is invisible in the typing -- `on::<E>()` reads the same for both and the handler signature is identical. Only `KeydoEvent::addressed_to` decides, and 31 of the 32 events in the tree take the `None` default. A plugin handler can tell at runtime, since an unaddressed event runs it once with no window; a widget cannot, because an unaddressed event is dispatched once per window and `ctx.window_id()` is its own window either way. `PickerRefresh` carries an empty payload, so every picker widget in every window wakes on any picker's refresh with nothing to filter on

19. `keydo_lsp` asks one server per feature -- the first in the configured list that offers it (`LspPlugin::ask`). Helix fans every read-only query out to all of them and merges: goto definition/declaration/type-definition/implementation, references, hover, code actions, document symbols, workspace symbols and inlay hints all collect from every server with the feature, and only document highlight takes the first (`language_server_with_feature!`, whose doc comment says it is for user-initiated requests only). Operations that mutate -- rename, formatting -- go to one server in both editors, correctly. The gap bites hardest on code actions, where the canonical pairs are typescript-language-server + eslint and pyright + ruff: the linter carries the quickfixes and the type checker is the one you list first, so the fixes are never offered and nothing reports it -- the request succeeds, it just went to the wrong server. References is the same shape, weaker; hover is cosmetic (Helix shows every server's, each tagged with its name, in one popup). The fix is not a signature change: `ask` grows an accumulator keyed by the asking window and feature with a count of outstanding replies, each feature merges its own answer shape, and the new failure modes -- one server slow, one dead mid-flight, partial results -- need covering. Its own PR, after the stack lands

20. Make ways keydo_lsp configurable -- the way info is hovered (maybe), icons, where errors / info are shown on hover (top right vs underline)

21. Malformed edits on the two mutating paths are swallowed, and the two paths disagree about how. `format::edits_of` is `Vec::deserialize(result).unwrap_or_default()`, so one unreadable edit in a formatting answer yields no edits at all and `format` skips the dispatch on `!edits.is_empty()` -- the user presses format, the file does not change, and nothing is reported; it is indistinguishable from an already-formatted file. `wire::workspace::text_edits` is `filter_map(|item| TextEdit::deserialize(item).ok())`, so one unreadable edit in a rename is dropped and the rest are applied -- the symbol is renamed in nine places out of ten and the file no longer compiles, again silently. Neither is the right policy for an operation that rewrites a document: partial application is worse than none, and `WorkspaceEdit::from_wire` already carries an `Unusable::Unreadable` path with a test, so the machinery to refuse loudly exists and neither of these reaches for it. One change: both refuse the whole set and report, with the failure surfaced the way a server error already is. Its own PR -- it changes what happens to people's buffers, and #31 is too large to carry it

22. Plugins cannot build an `ExecutionContext` or a `ViewContext`, so no plugin can test a decision made inside a widget. `keydo_core::test::runtime` is `#[cfg(test)] pub(crate)` (`crates/keydo_core/src/test.rs:186`), doubly unreachable from outside the crate, and `GlobalRuntime::new` reads the developer's own `~/.config/keydo/languages.toml` and theme from disk, so a plugin cannot stand one up by hand either. The workaround people reached for is to extract the decision into a free predicate and unit-test that, leaving the `if` that consults it bare: `ui::loading` pins `shows(bool, usize)` while hardcoding its argument to `true` paints the loading panel over pickers and every non-editor window; `hover::still_describes` is pinned while neutering the `if` in `HoverPanel::settle` means the panel never closes again; `format`'s wire options were only testable once lifted out into `options_of`. Three independent audits found the same shape in three unrelated files and each time the call site survived mutation with the whole suite green. The fix is upstream of all of them -- expose `test::runtime::env` to plugins behind a feature and let the call sites be driven directly, then revisit whether the extractions still earn their place
