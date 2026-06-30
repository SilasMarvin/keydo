1. Fix janky movement when typing causes the screen to move to the right -- the cursor lags one character behind where it should be

2. Clearly define keydo invariants that are required to be followed by AI Agents -- what does a good change in keydo's repo look like -- what does a bad change look like

3. Wire up undo/redo -- history.rs exists in core but nothing records transactions. Editor::apply_edit is the natural recording point (Transaction::invert already exists); then u/U actions in keydo_helix_movement. Until then d/x/o edits are irreversible

4. Stale-mode window in the runner -- handle_term classifies each key against the mode at arrival, but mode changes ride the queued bus, so keys batched behind a mode-changing keybind are classified under the old mode (typing "ij" fast can fire MoveLineDown instead of inserting j; a digit can be swallowed as a count then discarded by the mode reset instead of self-inserting). Fix is architectural: drain pending dispatches before classifying the next key, or re-stamp classification at execution

5. Allow for inline actions to have valid registry metadata so they can be discoverable via search, etc...

6. Evaluate range, selection, etc... that we took in from Helix -- what do we want to leave, what do we want to remove. Do we want things like `ensure_invariants`?

7. Move some items not directly related to search out of the search plugin and into helix movement plugin (or wherver they belong) if they exist there otherwise remove -- we don't need new fancy search things
