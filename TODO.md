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
