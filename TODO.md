1. Fix janky movement when typing causes the screen to move to the right -- the cursor lags one character behind where it should be

2. Clearly define keydo invariants that are required to be followed by AI Agents -- what does a good change in keydo's repo look like -- what does a bad change look like

3. Persist the visual column across vertical movement -- Range.old_visual_position exists (vendored from helix) but movement::move_vertically never sets/reads it, so j/k through a line shorter than your column permanently clamps the column. Port helix's old_visual_position handling

4. Wire up undo/redo -- history.rs exists in core but nothing records transactions. Editor::apply_edit is the natural recording point (Transaction::invert already exists); then u/U actions in keydo_helix_movement. Until then d/x/o edits are irreversible

5. Stale-mode window in the runner -- handle_term classifies each key against the mode at arrival, but mode changes ride the queued bus, so keys batched behind a mode-changing keybind are classified under the old mode (typing "ij" fast can fire MoveLineDown instead of inserting j; a digit can be swallowed as a count then discarded by the mode reset instead of self-inserting). Fix is architectural: drain pending dispatches before classifying the next key, or re-stamp classification at execution

6. Plugin action dispatch does a linear scan -- the runner's ActionKind::Plugin arm iterates every plugin calling handle_action until one owns the action id. Action ids are globally unique (registry rejects dupes), so this is just a lookup, not arbitration. Build an ActionId->plugin index at registration (the owning plugin TypeId is already submitted via PluginActionRegistration) and dispatch directly. Minor; only matters if plugin count or dispatch frequency grows

7. Allow for inline actions to have valid registry metadata so they can be discoverable via search, etc...

8. Move all crates and plugins to parking_lot

9. Rename keydo_finder to keydo_file_search

10. Evaluate range, selection, etc... that we took in from Helix -- what do we want to leave, what do we want to remove. Do we want things like `ensure_invariants`?

11. Move some items not directly related to search out of the search plugin and into helix movement plugin (or wherver they belong) if they exist there otherwise remove -- we don't need new fancy search things

12. Add some kind of WidgetContext that we pass into render and input handling? So the widget knows who it is / has its id? -- this needs to be thought out more
-- It might replace: 
    ```        
        let maybe_active_editor_mode =
            if let Some(active_handle) = ctx.snapshot().main_widget.typed::<Editor>() {
                Some(self.movement.cursor_style(&active_handle.mode))
            } else {
                None
            };
    ```
