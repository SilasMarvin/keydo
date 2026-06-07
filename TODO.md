1. Fix janky movement when typing causes the screen to move to the right -- the cursor lags one character behind where it should be
2. Clearly define keydo invariants that are required to be followed by AI Agents -- what does a good change in keydo's repo look like -- what does a bad change look like
3. Render selections in the document text area -- w/x/e/b build multi-char selections but nothing highlights them (only the gutter gets is_selected per line). Needs a ui.selection background pass in document rendering + theme key
4. Persist the visual column across vertical movement -- Range.old_visual_position exists (vendored from helix) but movement::move_vertically never sets/reads it, so j/k through a line shorter than your column permanently clamps the column. Port helix's old_visual_position handling
5. Wire up undo/redo -- history.rs exists in core but nothing records transactions. Editor::apply_edit is the natural recording point (Transaction::invert already exists); then u/U actions in keydo_helix_movement. Until then d/x/o edits are irreversible
6. Preview doesn't update with search for the picker
