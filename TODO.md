1. Fix janky movement when typing causes the screen to move to the right -- the cursor lags one character behind where it should be

2. Clearly define keydo invariants that are required to be followed by AI Agents -- what does a good change in keydo's repo look like -- what does a bad change look like

3. Render selections in the document text area -- w/x/e/b build multi-char selections but nothing highlights them (only the gutter gets is_selected per line). Needs a ui.selection background pass in document rendering + theme key

4. Persist the visual column across vertical movement -- Range.old_visual_position exists (vendored from helix) but movement::move_vertically never sets/reads it, so j/k through a line shorter than your column permanently clamps the column. Port helix's old_visual_position handling

5. Wire up undo/redo -- history.rs exists in core but nothing records transactions. Editor::apply_edit is the natural recording point (Transaction::invert already exists); then u/U actions in keydo_helix_movement. Until then d/x/o edits are irreversible

6. Stale-mode window in the runner -- handle_term classifies each key against the mode at arrival, but mode changes ride the queued bus, so keys batched behind a mode-changing keybind are classified under the old mode (typing "ij" fast can fire MoveLineDown instead of inserting j; a digit can be swallowed as a count then discarded by the mode reset instead of self-inserting). Fix is architectural: drain pending dispatches before classifying the next key, or re-stamp classification at execution

7. Plugin action dispatch does a linear scan -- the runner's ActionKind::Plugin arm iterates every plugin calling handle_action until one owns the action id. Action ids are globally unique (registry rejects dupes), so this is just a lookup, not arbitration. Build an ActionId->plugin index at registration (the owning plugin TypeId is already submitted via PluginActionRegistration) and dispatch directly. Minor; only matters if plugin count or dispatch frequency grows

8. Allow for inline actions to have valid registry metadata so they can be discoverable via search, etc...

9. ~~Move all crates and plugins to parking_lot~~ Done in #6

10. ~~Rename keydo_finder to keydo_file_search~~ Done in #7

11. Evaluate range, selection, etc... that we took in from Helix -- what do we want to leave, what do we want to remove. Do we want things like `ensure_invariants`?

12. Move some items not directly related to search out of the search plugin and into helix movement plugin (or wherver they belong) if they exist there otherwise remove -- we don't need new fancy search things

13. Add some kind of WidgetContext that we pass into render and input handling? So the widget knows who it is / has its id? -- this needs to be thought out more
-- It might replace: 
    ```        
        let maybe_active_editor_mode =
            if let Some(active_handle) = ctx.snapshot().main_widget.typed::<Editor>() {
                Some(self.movement.cursor_style(&active_handle.mode))
            } else {
                None
            };
    ```
